# ADR 0002: The code keeps its session and tab names for terminals

- Status: accepted. Superseded in part by ADR 0006
- Date: 2026-11-30

Since slice 6aa-1, the app and the docs call a running program a **terminal**, and keep **session** for an agent CLI's conversation (`GLOSSARY.md`). The code still says session or tab for a terminal: `SessionInfo`, `SessionState`, `CreateSessionRequest`, `src/features/sessions`, `tab_id` (about 1,100 uses, against about 18 for `terminal_id`) and the local API's `/v1/sessions` routes. On 2026-11-30 the user decided to leave those names as they are. The `/v1/sessions` routes and the JSON fields the `marshell` CLI and the Marshell skill read are contracts that agents and scripts already use, and a rename would break them for no gain anyone using Marshell can see. New code says "terminal"; existing session and tab names are not renamed in passing.

## Considered options

- A rename slice after the switch, done as expand, migrate, contract.
- Renaming whatever each ticket touches, which would leave the code with both names for a long time.
