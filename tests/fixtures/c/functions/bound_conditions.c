void reset(int x) {
    x++;
#ifdef MULTI
    if (x) {
#endif
    x++;
#ifdef MULTI
    }
#endif
}

int reject(int y) {
#if EAP
    if (y == 1) {
#endif
#if CHAP
    if (y == 2) {
#endif
#if PAP
    y++;
#endif
#if CHAP
    }
#endif
#if EAP
    }
#endif
    return y;
}

int request(int z) {
#if EAP
    if (z) {
#endif
#if CHAP
    z++;
#endif
#if EAP
    }
#endif
    return z;
}
