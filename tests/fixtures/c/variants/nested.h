#ifdef MODE_A
#ifdef EXTRA
int nested_a_extra;
#else
int nested_a_plain;
#endif
#else
#ifdef EXTRA
int nested_extra;
#else
int nested_plain;
#endif
#endif
