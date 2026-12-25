static portTASK_FUNCTION_PROTO( prvIdle, pvParameters ) PRIVILEGED_FUNCTION;
#if CFG_A
static portTASK_FUNCTION_PROTO( prvA, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_B
static portTASK_FUNCTION_PROTO( prvB, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_C
static portTASK_FUNCTION_PROTO( prvC, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_D
static portTASK_FUNCTION_PROTO( prvD, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_E
static portTASK_FUNCTION_PROTO( prvE, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_F
static portTASK_FUNCTION_PROTO( prvF, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_G
static portTASK_FUNCTION_PROTO( prvG, pvParameters ) PRIVILEGED_FUNCTION;
#endif
#if CFG_H
static portTASK_FUNCTION_PROTO( prvH, pvParameters ) PRIVILEGED_FUNCTION;
#endif
int after_protos(void) { return 1; }
