// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Theo-lbg

// New-release check, run from the administrator's browser: the server stays free of outbound
// HTTPS and no one else's address is sent to GitHub.
const LATEST_URL = 'https://api.github.com/repos/Theo-lbg/Drivich/releases/latest';
const CACHE_KEY = 'drivich.latest-release';
const TTL_MS = 12 * 3_600_000;

export type Release = { version: string; url: string };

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

function readCache(): { at: number; release: Release | null } | null {
	try {
		const raw = localStorage.getItem(CACHE_KEY);
		return raw ? JSON.parse(raw) : null;
	} catch {
		return null;
	}
}

/** Latest published release, or null when unreachable (offline server, rate limit…). Cached 12 h. */
export async function latestRelease(): Promise<Release | null> {
	const cached = readCache();
	if (cached && Date.now() - cached.at < TTL_MS) return cached.release;
	let release: Release | null = null;
	try {
		const res = await fetch(LATEST_URL, { headers: { Accept: 'application/vnd.github+json' }, referrerPolicy: 'no-referrer' });
		if (res.ok) {
			const j = await res.json();
			if (typeof j.tag_name === 'string' && typeof j.html_url === 'string' && j.html_url.startsWith('https://github.com/')) {
				release = { version: j.tag_name.replace(/^v/i, ''), url: j.html_url };
			}
		}
	} catch {
		/* ignore: the badge simply does not show */
	}
	try {
		localStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), release }));
	} catch {
		/* storage unavailable */
	}
	return release;
}
