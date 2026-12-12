-- Native-authoritative definitions and opaque vault references, never credentials.
CREATE TABLE custom_integrations (
    id TEXT PRIMARY KEY,
    state_json TEXT NOT NULL
);
