-- Existing vendor parity: credentials are local plaintext, not vault-encrypted.
CREATE TABLE cisco_sse_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    api_key TEXT NOT NULL,
    api_secret TEXT NOT NULL,
    deployment TEXT NOT NULL DEFAULT 'global' CHECK (deployment IN ('global', 'australia')),
    child_org_id TEXT NOT NULL DEFAULT ''
);
