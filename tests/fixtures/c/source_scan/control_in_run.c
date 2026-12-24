int control_in_call(int x) {
  WRAP(x, if (x) x++);
  return x;
}
int control_in_group(int x) {
  int v = FOO(while (x) x--);
  return v;
}
int kept(int x) { return x; }
