void extension_prefix(void) {
    void *p = __extension__ &&done;
    goto *p;
    done: ;
}

int binary_and(int x, int y) { return x && y; }
void label_address(void) { goto *&&done; done: ; }

int live_group_context(int x) {
    return
#if SIZED
        sizeof
#endif
        (x) && x;
}
