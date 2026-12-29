#include "flag.h"

int hits;
int isr_only;
int main_only;
int common;
int cell;
int *cell_at = &cell;
const int scale = 2;

void common_use(void) { common++; }
void count_hit(void) {
  hits++;
  isr_only += cell * scale;
  common_use();
}
int poll(void) {
  main_only++;
  common_use();
  return hits + scale + flag;
}
