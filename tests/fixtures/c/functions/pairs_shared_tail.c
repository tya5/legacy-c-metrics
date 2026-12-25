int send(int p) {
#ifdef CHECKSUM
  return send_chk(p, 0);
}
int send_chk(int p, int c) {
#endif
  return p;
}
int after(void) { return 1; }
