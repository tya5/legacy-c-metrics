void inventory(int x) {
#if 0 && 1
    if (x) { for (;;) { break; } }
#elif SECOND
    while (x) --x;
#else
    ++x;
#endif
#if OPTIONAL
    if (x) ++x;
#endif
    if (x) --x;
}

void shared(int x) {
#if FLAG
    if (x) {
#else
    if (x) {
#endif
        if (x) --x;
    }
}

void shared_label(int x) {
#if FLAG
    switch (x) {
#else
    switch (0) {
#endif
        case 0: break;
    }
}

#if FLAG
void same(int x) {}
#else
void same(int x) { if (x) ++x; }
#endif
