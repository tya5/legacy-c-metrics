/* C ABI of the legacy-c-metrics analysis engine (docs/decisions.md ADR-010). */
#ifndef LCM_ENGINE_H
#define LCM_ENGINE_H

#include <stdint.h>

#if defined(_WIN32)
#if defined(LCM_ENGINE_BUILDING)
#define LCM_API __declspec(dllexport)
#else
#define LCM_API __declspec(dllimport)
#endif
#else
#define LCM_API __attribute__((visibility("default")))
#endif

#define LCM_ABI_VERSION 1u

#ifdef __cplusplus
extern "C" {
#endif

typedef struct lcm_status {
  int32_t code;        /* 0 = success */
  const char *message; /* static lifetime; never freed */
} lcm_status;

/* Request/result JSON schemas: schemas/engine-request.schema.json and
 * schemas/engine-result.schema.json. */
LCM_API uint32_t lcm_abi_version(void);
LCM_API lcm_status lcm_analyze_file(const char *request_json,
                                    char **result_json);
LCM_API void lcm_free_string(char *value);

#ifdef __cplusplus
}
#endif

#endif /* LCM_ENGINE_H */
