#define OPEN (
#define END )
#define CLOSE }
int kept(void) { return 0; }
int macro_header OPEN void END { return 0; }
int hidden(void) {
  return 0;
CLOSE
