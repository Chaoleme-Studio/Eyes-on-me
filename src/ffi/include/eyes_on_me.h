#ifndef EYES_ON_ME_FFI_H
#define EYES_ON_ME_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define EYES_OK 0
#define EYES_ERR_INVALID_ARG -1
#define EYES_ERR_RUNTIME -2
#define EYES_ERR_PANIC -3

/* Opaque handle for a raw callback-only collector instance. */
typedef struct EyesCollectorHandle EyesCollectorHandle;

/*
 * Opaque handle for a turnkey agent instance:
 * capture + privacy filter + screenshots + durable spool + HTTP upload + remote control.
 * Host applications do NOT need to implement transport, retry, or ingestion logic.
 */
typedef struct EyesAgentHandle EyesAgentHandle;

/*
 * Callback invoked from the background dispatch thread.
 * `event_json` is a UTF-8 NUL-terminated JSON string representing an ActivityEvent.
 * It is only valid for the duration of the call; copy it if you need to retain it.
 * Implementations MUST be thread-safe. May be NULL in eyes_agent_create.
 */
typedef void (*EyesEventCallback)(const char *event_json, void *user_data);

/* Library version string (static, do NOT free). */
const char *eyes_version(void);

/* Frees any heap string returned by eyes_* functions. Safe on NULL. */
void eyes_string_free(char *ptr);

/* ── Turnkey drop-in agent (built-in spool + HTTP transport to server) ─────── */
EyesAgentHandle *eyes_agent_create(
    const char *config_json,
    EyesEventCallback optional_callback,
    void *user_data,
    char **out_error);

int32_t eyes_agent_start(EyesAgentHandle *handle, char **out_error);
int32_t eyes_agent_stop(EyesAgentHandle *handle);
int32_t eyes_agent_pause(EyesAgentHandle *handle);
int32_t eyes_agent_resume(EyesAgentHandle *handle);
int32_t eyes_agent_is_paused(const EyesAgentHandle *handle);
int32_t eyes_agent_is_running(const EyesAgentHandle *handle);
char *eyes_agent_diagnostics_json(const EyesAgentHandle *handle);
void eyes_agent_destroy(EyesAgentHandle *handle);

/* ── Raw callback-only collector lifecycle ─────────────────────────────────── */
EyesCollectorHandle *eyes_collector_create(
    const char *config_json,
    EyesEventCallback callback,
    void *user_data,
    char **out_error);

int32_t eyes_collector_start(EyesCollectorHandle *handle, char **out_error);
int32_t eyes_collector_stop(EyesCollectorHandle *handle);
int32_t eyes_collector_pause(EyesCollectorHandle *handle);
int32_t eyes_collector_resume(EyesCollectorHandle *handle);
int32_t eyes_collector_is_paused(const EyesCollectorHandle *handle);
int32_t eyes_collector_is_running(const EyesCollectorHandle *handle);
char *eyes_collector_diagnostics_json(const EyesCollectorHandle *handle);
void eyes_collector_destroy(EyesCollectorHandle *handle);

/* ── Stateless utilities (caller frees returned string with eyes_string_free) ─ */
char *eyes_classify_event_json(const char *event_json, const char *rules_json);
char *eyes_apply_privacy_json(const char *event_json, const char *filters_json);
char *eyes_compute_focus_json(
    const char *activities_json,
    const char *range_start_rfc3339,
    const char *range_end_rfc3339);
char *eyes_redact_text(const char *text, const char *extra_terms_json);

#ifdef __cplusplus
}
#endif

#endif /* EYES_ON_ME_FFI_H */
