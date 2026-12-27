# Jellyfin API spec

A description of the Jellyfin HTTP API and live socket, for building a compatible server.

Sources: Jellyfin server commit `17c3d43` (13.0.0, unreleased), its published API file, the released 12.4 source and API file, and live checks against a local 13.0.0 test server.

| Where | What |
| --- | --- |
| `spec/openapi.json` | The full API: 434 operations and 367 data types with every field. Extra marks: `x-origin` (published, source-only, plugin, 12.4-only, 12.4-source-only), `x-in-12.4`, `x-in-13`, `x-delimiter`, `x-used-by`, `x-same-as`, `x-source`. |
| `.se/` | The same operations in se, plus access rights, live messages, format rules, issues, client contracts and questions. Run `se status`, `se list ISS`, `se list RUL`, `se list OQ`. |
| `spec/rules-and-issues.batch` | The rules, issues and questions as they were loaded into se. |
| `source/` | The inputs, the check results, and `existing-database.json`: the original server's 31 tables, for a later library import. |
| `tools/` | `extract_routes.py`, `client_usage.py`, `build_openapi.py`, `make_batch.py`, `link_contracts.py` build the spec. `verify.py ../jellyfin` checks it is complete. `lint_api.py` finds design problems. `probe.py` and `probe_access.py` check a running server. |

Known limits
- Live checks were made on 13.0.0-dev only. The 12.4 source has the same format, sign-in and socket code.
- `x-used-by` comes from matching function names in the apps' code. It may include calls no longer made and miss addresses built at run time.
- Descriptions of error answers are incomplete at the source. Real answers must be recorded from a running server.
- The spec says what goes in and out, not how the server decides (library scanning, metadata matching, playback choices, video conversion).
