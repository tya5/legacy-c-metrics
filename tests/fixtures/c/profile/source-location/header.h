const char *direct_header = __builtin_FILE_NAME();
#define HEADER_FILE() __builtin_FILE()
const char *wrapped = HEADER_FILE();
