int kept(void) { return 0; }
int uncertain(void) {
  int z = a
#if A
  (a
#else
  [a
#endif
#if B
  (a
#else
  [a
#endif
#if C
  (a
#else
  [a
#endif
#if D
  (a
#else
  [a
#endif
#if E
  (a
#else
  [a
#endif
#if F
  (a
#else
  [a
#endif
#if G
  (a
#else
  [a
#endif
#if G
  )
#else
  ]
#endif
#if F
  )
#else
  ]
#endif
#if E
  )
#else
  ]
#endif
#if D
  )
#else
  ]
#endif
#if C
  )
#else
  ]
#endif
#if B
  )
#else
  ]
#endif
#if A
  )
#else
  ]
#endif
  ;
  return z;
}
int not_proven(void) { return 0; }
