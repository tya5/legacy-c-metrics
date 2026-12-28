int twin(void);
int self_rec(int n);
int three(void);

int calls_twin(void) { return twin(); }
int reach_amb(void) { return calls_twin() + three(); }
int amb_and_rec(void) { return calls_twin() + self_rec(1); }
