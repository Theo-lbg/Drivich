// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Theo-lbg

//! Global search, with the usual file-manager behaviour: instant suggestions
//! while typing, then a full results page with Type / Owner / Date / Location
//! filters and an "advanced search" form.
//!
//! What is searched: file and folder names (substring, accelerated by a
//! trigram index), and the text content of text-like files (extracted by the
//! worker into `blob_text`). Results are always restricted in SQL to what the
//! caller owns or that has been shared with them; nothing is filtered after the
//! fact.

use crate::db::Pool;
use crate::error::{CoreError, Result};
use crate::models::{Node, node_select};
use crate::nodes::{Page, type_predicate};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Postgres, QueryBuilder};
use uuid::Uuid;

const VISIBLE_CTE: &str = "WITH RECURSIVE shared_tree AS ( \
    SELECT n.id FROM nodes n JOIN shares s ON s.node_id = n.id WHERE s.grantee_id = ";

#[derive(Debug, Clone, Default)]
pub struct SearchParams {
    /// Free text: matches names and content.
    pub q: Option<String>,
    /// Advanced: name contains.
    pub name: Option<String>,
    /// Advanced: content contains the words.
    pub words: Option<String>,
    pub type_filter: Option<String>,
    /// `me` or `others`.
    pub owner: Option<String>,
    pub modified_from: Option<DateTime<Utc>>,
    pub modified_to: Option<DateTime<Utc>>,
    /// `drive`, `shared`, `starred` or `trash`. Default: everything visible, not trashed.
    pub location: Option<String>,
    pub in_folder: Option<Uuid>,
    pub limit: i64,
    /// Opaque `next_cursor` of the previous page; `None` = first page.
    pub cursor: Option<String>,
}

/// Where the previous page stopped, in the result order: name-match rank,
/// then most recently modified first, then id. Keyset paging costs the same on
/// page 100 as on page 1, unlike OFFSET.
#[derive(Debug, Serialize, Deserialize)]
struct SearchCursor {
    r: i32,
    ts: DateTime<Utc>,
    id: Uuid,
}

fn encode_cursor(c: &SearchCursor) -> String {
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(c).unwrap_or_default())
}

fn decode_cursor(raw: &str) -> Result<SearchCursor> {
    let bytes = URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| CoreError::bad("invalid cursor"))?;
    serde_json::from_slice(&bytes).map_err(|_| CoreError::bad("invalid cursor"))
}

/// A result row and its name-match rank (0 exact, 1 prefix, 2 contains, 3 other).
#[derive(FromRow)]
struct Hit {
    #[sqlx(flatten)]
    node: Node,
    search_rank: i32,
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn clean(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(200).collect())
}

pub async fn search(pool: &Pool, user: Uuid, p: SearchParams) -> Result<Page> {
    let limit = p.limit.clamp(1, 100);
    let q = clean(&p.q);
    let name = clean(&p.name);
    let words = clean(&p.words);

    let after = p.cursor.as_deref().map(decode_cursor).transpose()?;

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(VISIBLE_CTE);
    qb.push_bind(user);
    qb.push(" UNION SELECT c.id FROM nodes c JOIN shared_tree t ON c.parent_id = t.id) ");
    // The filtered rows go in a subquery so that the rank has a name the paging
    // condition and the ORDER BY can both use.
    qb.push("SELECT * FROM (");
    // Non-owners get a conservative role label; actions are re-authorized server-side.
    let role_expr = format!("CASE WHEN n.owner_id = '{user}'::uuid THEN 'owner' ELSE 'viewer' END");
    let select = node_select(&role_expr);
    let (columns, from) = select
        .split_once(" FROM nodes n ")
        .expect("NODE_SELECT reads from `nodes n`");
    qb.push(columns).push(", ");
    match q.as_ref().or(name.as_ref()) {
        // Exact name first, then names that start with the text, then the rest.
        Some(text) => {
            let lq = text.to_lowercase();
            qb.push("CASE WHEN lower(n.name) = ").push_bind(lq.clone());
            qb.push(" THEN 0 WHEN lower(n.name) LIKE ")
                .push_bind(format!("{}%", escape_like(&lq)))
                .push(" ESCAPE '\\'");
            qb.push(" THEN 1 WHEN lower(n.name) LIKE ")
                .push_bind(format!("%{}%", escape_like(&lq)))
                .push(" ESCAPE '\\'");
            qb.push(" THEN 2 ELSE 3 END");
        }
        None => {
            qb.push("3");
        }
    }
    qb.push(" AS search_rank FROM nodes n ").push(from);
    qb.push(" WHERE (n.owner_id = ").push_bind(user);
    qb.push(" OR n.id IN (SELECT id FROM shared_tree))");

    match p.location.as_deref() {
        None => {
            qb.push(" AND n.trashed_at IS NULL");
        }
        Some("drive") => {
            qb.push(" AND n.trashed_at IS NULL AND n.owner_id = ")
                .push_bind(user);
        }
        Some("shared") => {
            qb.push(" AND n.trashed_at IS NULL AND n.owner_id <> ")
                .push_bind(user);
        }
        Some("starred") => {
            qb.push(" AND n.trashed_at IS NULL AND n.starred AND n.owner_id = ")
                .push_bind(user);
        }
        Some("trash") => {
            qb.push(" AND n.trashed_at IS NOT NULL AND n.owner_id = ")
                .push_bind(user);
        }
        Some(_) => return Err(CoreError::bad("unknown location")),
    }
    match p.owner.as_deref() {
        None | Some("") | Some("any") => {}
        Some("me") => {
            qb.push(" AND n.owner_id = ").push_bind(user);
        }
        Some("others") => {
            qb.push(" AND n.owner_id <> ").push_bind(user);
        }
        Some(_) => return Err(CoreError::bad("unknown owner filter")),
    }
    if let Some(t) = p
        .type_filter
        .as_deref()
        .filter(|t| !t.is_empty() && *t != "any")
    {
        let pred = type_predicate(t).ok_or_else(|| CoreError::bad("unknown type filter"))?;
        qb.push(" AND ").push(pred);
    }
    if let Some(from) = p.modified_from {
        qb.push(" AND n.updated_at >= ").push_bind(from);
    }
    if let Some(to) = p.modified_to {
        qb.push(" AND n.updated_at < ").push_bind(to);
    }
    if let Some(folder) = p.in_folder {
        // Direct children of the folder ("in this folder").
        qb.push(" AND n.parent_id = ").push_bind(folder);
    }
    if let Some(q) = &q {
        let like = format!("%{}%", escape_like(&q.to_lowercase()));
        qb.push(" AND (lower(n.name) LIKE ")
            .push_bind(like)
            .push(" ESCAPE '\\'");
        qb.push(" OR EXISTS (SELECT 1 FROM blob_text bt WHERE bt.blob_id = n.blob_id AND bt.tsv @@ plainto_tsquery('simple', ")
            .push_bind(q.clone())
            .push(")))");
    }
    if let Some(name) = &name {
        let like = format!("%{}%", escape_like(&name.to_lowercase()));
        qb.push(" AND lower(n.name) LIKE ")
            .push_bind(like)
            .push(" ESCAPE '\\'");
    }
    if let Some(w) = &words {
        qb.push(" AND EXISTS (SELECT 1 FROM blob_text bt WHERE bt.blob_id = n.blob_id AND bt.tsv @@ plainto_tsquery('simple', ")
            .push_bind(w.clone())
            .push("))");
    }

    qb.push(") hits");
    if let Some(c) = &after {
        // Strictly after the last row of the previous page, in the ORDER BY below.
        qb.push(" WHERE hits.search_rank > ").push_bind(c.r);
        qb.push(" OR (hits.search_rank = ").push_bind(c.r);
        qb.push(" AND (hits.updated_at < ").push_bind(c.ts);
        qb.push(" OR (hits.updated_at = ").push_bind(c.ts);
        qb.push(" AND hits.id > ").push_bind(c.id).push(")))");
    }
    qb.push(" ORDER BY hits.search_rank, hits.updated_at DESC, hits.id LIMIT ")
        .push_bind(limit + 1);

    let mut rows: Vec<Hit> = qb.build_query_as().fetch_all(pool).await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|h| {
            encode_cursor(&SearchCursor {
                r: h.search_rank,
                ts: h.node.updated_at,
                id: h.node.id,
            })
        })
    } else {
        None
    };
    Ok(Page {
        items: rows.into_iter().map(|h| h.node).collect(),
        next_cursor: next,
    })
}

#[derive(Debug, Serialize, FromRow, utoipa::ToSchema)]
pub struct Suggestion {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    pub mime: Option<String>,
    pub parent_id: Option<Uuid>,
    pub parent_name: Option<String>,
    pub thumb_state: Option<String>,
}

/// Up to 8 quick matches for the dropdown under the search box: names only
/// (content matches belong to the full results page, to keep this fast).
pub async fn suggest(pool: &Pool, user: Uuid, q: &str) -> Result<Vec<Suggestion>> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(vec![]);
    }
    let lq: String = q.to_lowercase().chars().take(100).collect();
    let sql = format!(
        "{VISIBLE_CTE} $1 UNION SELECT c.id FROM nodes c JOIN shared_tree t ON c.parent_id = t.id) \
         SELECT n.id, n.kind, n.name, n.mime, n.parent_id, p.name AS parent_name, b.thumb_state \
         FROM nodes n LEFT JOIN nodes p ON p.id = n.parent_id LEFT JOIN blobs b ON b.id = n.blob_id \
         WHERE (n.owner_id = $1 OR n.id IN (SELECT id FROM shared_tree)) AND n.trashed_at IS NULL \
           AND lower(n.name) LIKE $2 ESCAPE '\\' \
         ORDER BY CASE WHEN lower(n.name) = $3 THEN 0 WHEN lower(n.name) LIKE $4 ESCAPE '\\' THEN 1 ELSE 2 END, \
                  n.updated_at DESC LIMIT 8"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(user)
        .bind(format!("%{}%", escape_like(&lq)))
        .bind(&lq)
        .bind(format!("{}%", escape_like(&lq)))
        .fetch_all(pool)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(escape_like("50%_off\\"), "50\\%\\_off\\\\");
    }
}
