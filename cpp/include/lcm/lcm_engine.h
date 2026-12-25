/* C ABI of the legacy-c-metrics analysis engine (docs/decisions.md ADR-010),
 * a static library linked into `lcm` (ADR-037). */
#ifndef LCM_ENGINE_H
#define LCM_ENGINE_H

#include <stdint.h>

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
uint32_t lcm_abi_version(void);
lcm_status lcm_analyze_file(const char *request_json, char **result_json);
void lcm_free_string(char *value);

#ifdef __cplusplus
}
#endif

#endif /* LCM_ENGINE_H */
