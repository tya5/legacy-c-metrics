START_TEST(first)
{
  ck_assert(1);
}
END_TEST
START_TEST(second)
{
  if (ck()) { run(); }
}
END_TEST
