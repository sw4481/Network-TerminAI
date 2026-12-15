# Domain Docs

## Layout

Single-context: `GLOSSARY.md` at the repo root and ADRs in `docs/adr/`.

## Before exploring

- Read the root `GLOSSARY.md`.
- If a root `GLOSSARY-MAP.md` exists, follow it to relevant context glossaries.
- Read ADRs relevant to the area being explored.

If any of these files or directories do not exist, proceed silently.
Do not create placeholders or suggest creating them upfront.
The domain-modeling skill creates them lazily as terms and decisions resolve.

## Vocabulary

Use glossary terms in issue titles, proposals, hypotheses, and tests.
Avoid synonyms the glossary explicitly rejects.
If a needed concept is missing, reconsider the terminology or note a
genuine gap for domain modeling.

## ADR conflicts

Surface conflicts with existing decisions explicitly rather than silently
overriding them, for example: “Contradicts ADR-0007; worth reopening because …”
