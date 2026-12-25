PACK_STRUCT_BEGIN
struct hdr {
  PACK_STRUCT_FIELD(u16_t v);
} PACK_STRUCT_STRUCT;
PACK_STRUCT_END
int after_pack(void) { return 0; }
