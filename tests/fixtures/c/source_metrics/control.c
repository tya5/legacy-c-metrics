int nest(int x, int y) {
  if (x) {
    for (;;) {
      while (y) {
        y--;
      }
      break;
    }
  } else if (y) {
    switch (x) {
      case 1:
        if (y) return 1;
        break;
      default:
        break;
    }
  } else {
    do {
      y++;
    } while (y < 3);
  }
  return 0;
}

int elseif_chain(int x) {
  if (x == 1) { return 1; } else if (x == 2) { return 2; } else if (x == 3) { return 3; } else { return 0; }
}

int else_block(int x) {
  if (x) { return 1; } else { if (x > 1) { return 2; } }
  return 0;
}

void flat(void) {}
