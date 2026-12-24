int macro_body(int x) {
  if (x) FOO(x) else bar();
  return x;
}
int after(int y) {
  return y ? 1 : 0;
}
