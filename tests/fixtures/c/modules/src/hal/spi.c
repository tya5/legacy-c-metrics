int spi_init(int a)
{
    if (a) return 1;
    return 0;
}

int spi_xfer(int a)
{
    if (a > 0) return 1;
    if (a > 1) return 2;
    return 0;
}
