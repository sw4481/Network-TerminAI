# Issue tracker: GitHub

Issues and specs live in `sw4481/Network-TerminAI`. Use the `gh` CLI.
Always pass `--repo sw4481/Network-TerminAI` because this clone has multiple remotes.

## Conventions

- Create: `gh issue create --repo sw4481/Network-TerminAI --title "..." --body-file <file>`
- Read: `gh issue view <number> --repo sw4481/Network-TerminAI --json number,title,body,labels,comments`
- List: `gh issue list --repo sw4481/Network-TerminAI --state open --json number,title,body,labels`
- Comment: `gh issue comment <number> --repo sw4481/Network-TerminAI --body-file <file>`
- Label: `gh issue edit <number> --repo sw4481/Network-TerminAI --add-label "..."` or `--remove-label "..."`
- Close: `gh issue close <number> --repo sw4481/Network-TerminAI --comment "..."`

When a skill says “publish to the issue tracker,” create a GitHub issue.
When it says “fetch the relevant ticket,” read the GitHub issue.

## Pull requests as a triage surface

**PRs as a request surface: no.**

## Wayfinding operations

- Map: one issue labelled `wayfinder:map`, containing Notes, Decisions-so-far, and Fog.
- Child: link tickets as GitHub sub-issues. If unavailable, add a task list
  to the map and `Part of #<map>` to each child's body.
- Ticket types: `wayfinder:research`, `wayfinder:prototype`,
  `wayfinder:grilling`, or `wayfinder:task`.
- Blocking: use native GitHub issue dependencies, which require the
  blocker's database id, not its issue number. If unavailable, put
  `Blocked by: #<number>` at the top of the child body.
- Frontier: first open, unassigned child in map order with no open blockers.
- Claim: assign the ticket to the driving developer.
- Resolve: comment with the answer, close the child, and add a summary
  and link to the map's Decisions-so-far.

## Existing automation

Triage labels do not authorize nightly execution. The Nightly Fixer Rules
in `CLAUDE.md`, including owner approval, remain authoritative.
