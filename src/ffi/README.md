# Eyes on Me Drop-In SDK (`eyes-on-me-ffi`)

Zero-code hot-pluggable dynamic library (`libeyes_on_me_ffi.dylib` / `libeyes_on_me_ffi.so` / `eyes_on_me_ffi.dll`) with C ABI (`include/eyes_on_me.h`).

## What a Host App Needs to Do

Nothing beyond loading the library and calling **2 functions**:

1. `eyes_agent_create(config_json, NULL, NULL, &err)`
2. `eyes_agent_start(handle, &err)`

The library handles everything internally:
- Active window & browser URL/domain capture (macOS / Windows / Linux)
- Privacy rules, incognito skip, secret/PII redaction
- Idle / lock / sleep clock-drift handling
- Optional screenshots & dHash deduplication
- Durable offline disk spool (`spoolDir`) + quarantine
- Automatic HTTP upload, retries, diagnostics, and remote pause/resume control polling against the Eyes on Me server (`/api/agent/*`)

If the host also wants local live events, pass an optional `EyesEventCallback`; otherwise pass `NULL`.

## Two Lower-Level Tiers (Optional)

- `eyes_collector_*`: raw OS capture delivering JSON events solely via callback (no HTTP/spool).
- Stateless helpers: `eyes_classify_event_json` (base category + semantic intent), `eyes_apply_privacy_json`, `eyes_compute_focus_json`, `eyes_redact_text`.

## Platform Notes

- **macOS**: Accessibility and Screen Recording (TCC) permissions attach to the **host application's** bundle ID and signing identity.
- **Server contract**: Server must accept `POST /api/agent/activity`, `POST /api/agent/status`, `POST /api/agent/diagnostics`, `GET /api/agent/control`, and `POST /api/agent/screenshots/{event_id}` using the configured `apiToken`.
