-- SPDX-License-Identifier: AGPL-3.0-or-later
-- Copyright (c) 2026 Theo-lbg

-- First-run setup is now recorded as a flag: existing instances have already done it.
INSERT INTO settings (key, value)
SELECT 'setup_complete', 'true'::jsonb WHERE EXISTS (SELECT 1 FROM users)
ON CONFLICT (key) DO NOTHING;
