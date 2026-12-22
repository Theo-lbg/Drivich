// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Theo-lbg

// New-release check, run from the administrator's browser: the server stays free of outbound
// HTTPS and no one else's address is sent to GitHub.
const RELEASES_URL = 'https://api.github.com/repos/Theo-lbg/Drivich/releases?per_page=30';
// v2: the cached value now says whether a breaking change is on the way.
const CACHE_KEY = 'drivich.releases.v2';
const TTL_MS = 12 * 3_600_000;

/** One published release, as the GitHub API returns it (only the fields used here). */
export type GithubRelease = { tag_name: string; html_url: string; body?: string | null; draft?: boolean; prerelease?: boolean };

export type Release = {
	version: string;
	url: string;
	/** Notes of every published release after the current one, newest first. */
	newer: { version: string; url: string; breaking: boolean }[];
};

/**
 * A release announces a breaking change with a heading in its notes, copied from
 * docs/UPGRADING.md by the release workflow ("🚨 Changements incompatibles"), or
 * the English one GitHub uses for the `breaking-change` label.
 */
const BREAKING_HEADING = /^#{1,4}\s*(?:🚨\s*)?(?:changements incompatibles|breaking changes?)\b/imu;

export function isBreaking(notes: string | null | undefined): boolean {
	return !!notes && BREAKING_HEADING.test(notes);
}

/** "v1.2.3-rc.1+build" → { core: [1, 2, 3], pre: ['rc', '1'] } (build metadata ignored). */
function parse(v: string): { core: number[]; pre: string[] } {
	const [main, ...rest] = v.trim().replace(/^v/i, '').split('+')[0].split('-');
	const pre = rest.join('-');
	return {
		core: main.split('.').map((n) => Number.parseInt(n, 10) || 0),
		pre: pre ? pre.split('.') : []
	};
}

/** Semantic-version order of two pre-release identifiers ("rc" vs "beta", "2" vs "10"). */
function comparePre(a: string, b: string): number {
	const na = /^\d+$/.test(a);
	const nb = /^\d+$/.test(b);
	if (na && nb) return Number(a) - Number(b);
	if (na !== nb) return na ? -1 : 1; // numbers sort before words
	return a < b ? -1 : a > b ? 1 : 0;
}

/** Whether `latest` comes after `current`; a final release comes after its pre-releases. */
export function isNewer(latest: string, current: string): boolean {
	const a = parse(latest);
	const b = parse(current);
	for (let i = 0; i < Math.max(a.core.length, b.core.length); i++) {
		const d = (a.core[i] ?? 0) - (b.core[i] ?? 0);
		if (d !== 0) return d > 0;
	}
	if (!a.pre.length || !b.pre.length) return !a.pre.length && b.pre.length > 0;
	for (let i = 0; i < Math.max(a.pre.length, b.pre.length); i++) {
		if (a.pre[i] === undefined) return false; // shorter = earlier (rc < rc.1)
		if (b.pre[i] === undefined) return true;
		const d = comparePre(a.pre[i], b.pre[i]);
		if (d !== 0) return d > 0;
	}
	return false;
}

/**
 * The newest published release after `current`, with every release in between:
 * a breaking change in any of them must be shown, even when skipping versions.
 * Drafts and pre-releases are ignored; null when the server is up to date.
 */
export function pendingUpdate(releases: GithubRelease[], current: string): Release | null {
	const newer = releases
		.filter((r) => !r.draft && !r.prerelease && typeof r.tag_name === 'string')
		.filter((r) => typeof r.html_url === 'string' && r.html_url.startsWith('https://github.com/'))
		.map((r) => ({ version: r.tag_name.replace(/^v/i, ''), url: r.html_url, breaking: isBreaking(r.body) }))
		.filter((r) => isNewer(r.version, current))
		.sort((x, y) => (isNewer(x.version, y.version) ? -1 : isNewer(y.version, x.version) ? 1 : 0));
	if (!newer.length) return null;
	return { version: newer[0].version, url: newer[0].url, newer };
}

/** The releases that announce a breaking change, oldest first (the order to read them in). */
export function breakingReleases(r: Release | null): Release['newer'] {
	return r ? r.newer.filter((n) => n.breaking).reverse() : [];
}

type Cached = { at: number; current: string; release: Release | null };

function readCache(): Cached | null {
	try {
		const raw = localStorage.getItem(CACHE_KEY);
		return raw ? JSON.parse(raw) : null;
	} catch {
		return null;
	}
}

/**
 * Pending update for a server running `current`, or null when up to date or when GitHub is
 * unreachable (offline server, rate limit…). Cached 12 h, and again after the server is updated.
 */
export async function latestRelease(current: string): Promise<Release | null> {
	const cached = readCache();
	if (cached && cached.current === current && Date.now() - cached.at < TTL_MS) return cached.release;
	let release: Release | null = null;
	try {
		const res = await fetch(RELEASES_URL, { headers: { Accept: 'application/vnd.github+json' }, referrerPolicy: 'no-referrer' });
		if (res.ok) {
			const list = await res.json();
			if (Array.isArray(list)) release = pendingUpdate(list, current);
		}
	} catch {
		/* ignore: the badge simply does not show */
	}
	try {
		localStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), current, release } satisfies Cached));
	} catch {
		/* storage unavailable */
	}
	return release;
}
