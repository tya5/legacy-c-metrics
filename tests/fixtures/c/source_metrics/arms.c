int arms(int x, int y) {
#if TARGET_A
  if (x) {
    while (y) { y--; }
  }
#else
  for (;;) {
    switch (x) {
      case 1: if (y) { return 1; } break;
      default: break;
    }
  }
#endif
  return 0;
}
