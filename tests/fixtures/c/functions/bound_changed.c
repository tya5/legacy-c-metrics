int first(int w) {
#if EAP
    if (w) {
#endif
#define CHAP 1
#if EAP
    }
#endif
    return w;
}

int second(int v) {
#if EAP
    if (v) {
#endif
#define PAP 1
#if EAP
    }
#endif
    return v;
}
