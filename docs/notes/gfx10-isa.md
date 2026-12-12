# The console GPU's instruction set (GFX10, RDNA 2)

The native code in the title's programs (docs/notes/shader-container.md) is decoded with AMD's
public manuals:

- RDNA 2: https://gpuopen.com/download/rdna2-shader-instruction-set-architecture.pdf
  ("RDNA 2", chapter 12 for instructions, chapter 13 "Microcode Formats");
- RDNA 1: https://gpuopen.com/download/RDNA_Shader_ISA_25September2020.pdf ("RDNA 1"),
  for the one instruction RDNA 2 removed and the console still has.

Both are linked from https://gpuopen.com/amd-isa-documentation/. Each fact below was checked
against the console compiler's listings of the eleven programs the title binds before its first
screen: every word the decoder reads there decodes to the listing's mnemonic and length.

## Each format is told apart by its top bits, and has its fields at fixed bits

Bits are of the first 32-bit word unless above 31 (then of the second). From RDNA 2,
chapter 13 (tables 63 to 106):

| Format | Encoding | Fields |
|---|---|---|
| SOP2 | [31:30] = 10 | SSRC0 [7:0], SSRC1 [15:8], SDST [22:16], OP [29:23] |
| SOPK | [31:28] = 1011 | SIMM16 [15:0], SDST [22:16], OP [27:23] |
| SOP1 | [31:23] = 1_0111_1101 | SSRC0 [7:0], OP [15:8], SDST [22:16] |
| SOPC | [31:23] = 1_0111_1110 | SSRC0 [7:0], SSRC1 [15:8], OP [22:16] |
| SOPP | [31:23] = 1_0111_1111 | SIMM16 [15:0], OP [22:16] |
| SMEM | [31:26] = 111101 | SBASE [5:0] (an SGPR pair or quad, its number halved), SDATA [12:6], DLC [14], GLC [16], OP [25:18], OFFSET [52:32] (signed byte offset), SOFFSET [63:57] (an SGPR, NULL for none) |
| VOP2 | [31] = 0 | SRC0 [8:0], VSRC1 [16:9], VDST [24:17], OP [30:25] |
| VOP1 | [31:25] = 0111111 | SRC0 [8:0], OP [16:9], VDST [24:17] |
| VOPC | [31:25] = 0111110 | SRC0 [8:0], VSRC1 [16:9], OP [24:17] (the result goes to VCC) |
| VOP3 (A) | [31:26] = 110101 | VDST [7:0] (an SGPR destination for compares), ABS [10:8], OPSEL [14:11], CLAMP [15], OP [25:16], SRC0 [40:32], SRC1 [49:41], SRC2 [58:50], OMOD [60:59], NEG [63:61] |
| VINTRP | [31:26] = 110010 | VSRC [7:0], ATTR_CHAN [9:8], ATTR [15:10], OP [17:16], VDST [25:18] |
| MUBUF | [31:26] = 111000 | OFFSET [11:0], OFFEN [12], IDXEN [13], GLC [14], DLC [15], LDS [16], OP [25:18], VADDR [39:32], VDATA [47:40], SRSRC [52:48] (an SGPR quad, its number over 4), SLC [54], TFE [55], SOFFSET [63:56] |
| MTBUF | [31:26] = 111010 | as MUBUF, but OP [18:16] and [53] (bit 53 is the opcode's bit 3), FORMAT [25:19] (the data format in memory), and no LDS bit |
| MIMG | [31:26] = 111100 | OP [0] and [24:18] (bit 0 is the opcode's bit 7), NSA [2:1], DIM [5:3], DLC [7], DMASK [11:8], UNRM [12], GLC [13], R128 [15], TFE [16], LWE [17], SLC [25], VADDR [39:32], VDATA [47:40], SRSRC [52:48] and SSAMP [57:53] (SGPR quads, numbers over 4), A16 [62], D16 [63] |
| DS | [31:26] = 110110 | OFFSET0 [7:0] and OFFSET1 [15:8] (one 16-bit offset, OFFSET1 above, for instructions with one address), GDS [17], OP [25:18], ADDR [39:32], DATA0 [47:40], DATA1 [55:48], VDST [63:56] |
| EXP | [31:26] = 111110 | EN [3:0], TARGET [9:4], COMPR [10], DONE [11], VM [12], VSRC0..3 [39:32], [47:40], [55:48], [63:56] |

VOP3 (bits [31:26] = 110101) is told apart from SMEM by its bits, and the 32-bit formats with
bit 31 set by [31:23] or [31:28] before the 2-bit SOP2 test. A MIMG instruction with NSA above 0
("non-sequential address") has that many more words, each four 8-bit VGPR numbers from its low
byte up (ADDR1 to ADDR12), the address's later components; VADDR is the first. One of the eleven
programs has one: `image_store` with NSA 1 and the word 0x00000601 has addresses v0, v1, v6.
Source: public: RDNA 2, chapter 13 and section 8.2.2 ("Image Non-Sequential Address"); observed:
the listings.
Used by: `tempo_shader::isa::decode`.

## A scalar source is one of 256 codes, a vector source one of 512

Scalar codes (RDNA 2, table 63): 0-105 SGPRs, 106/107 VCC_LO/HI, 108-123 trap temporaries,
124 M0, 125 NULL, 126/127 EXEC_LO/HI, 128 the integer 0, 129-192 the integers 1 to 64, 193-208
-1 to -16, 240-248 the floats 0.5, -0.5, 1.0, -1.0, 2.0, -2.0, 4.0, -4.0 and 1/(2π), 251 VCCZ,
252 EXECZ, 253 SCC, 255 a literal: the instruction's next word. A destination is one of codes 0
to 127. A vector source (VOP1, VOP2, VOPC SRC0 and VOP3 sources) is 9 bits: the same codes below
256, then 256-511 the VGPRs 0 to 255; codes 233, 234, 249 and 250 select DPP and SDWA forms the
eleven programs do not use.

Any 32-bit format, and VOP3, may take one literal: one more word after the instruction, used by
every source that names code 255.
Source: public: RDNA 2, table 63, the VOP2 table of SRC0 codes, section 6.1 ("Any of the 32-bit
microcode formats may use a 32-bit literal constant, as well VOP3"), section 6.2 ("At most one
literal constant can be used").
Used by: `tempo_shader::isa::{decode, Operand}`.

## A VOP1, VOP2 or VOPC instruction in VOP3 form has its opcode at 384, 256 or 0 above its own

"The VOP3 opcode is: VOP2 opcode + 0x100" (section 12.7.1), VOP1 opcode + 0x180 (section
12.8.1, which prints "VOP2"), VOPC opcode + 0 (section 12.9.1, which prints "VOP2" too).
Source: public: RDNA 2, sections 12.7.1, 12.8.1, 12.9.1; observed: `v_fmac_f32` and the compares in
VOP3 form in the listings.
Used by: `tempo_shader::isa::decode`.

## The opcodes the title's first screen uses

| Format | Opcode | Instruction |
|---|---|---|
| SOP2 | 14, 15, 16, 32 | S_AND_B32, S_AND_B64, S_OR_B32, S_LSHR_B32 |
| SOPK | 0 | S_MOVK_I32 |
| SOP1 | 3, 4, 10, 33 | S_MOV_B32, S_MOV_B64, S_WQM_B64, S_SWAPPC_B64 |
| SOPC | 6, 7 | S_CMP_EQ_U32, S_CMP_LG_U32 |
| SOPP | 0, 1, 2, 4, 5, 6, 7, 12, 31, 32 | S_NOP, S_ENDPGM, S_BRANCH, S_CBRANCH_SCC0, _SCC1, _VCCZ, _VCCNZ, S_WAITCNT, S_CODE_END, S_INST_PREFETCH |
| SMEM | 2, 3, 8, 9, 10, 11, 12 | S_LOAD_DWORDX4, X8, S_BUFFER_LOAD_DWORD, X2, X4, X8, X16 |
| VOP2 | 1, 3, 4, 5, 7, 16, 31, 37, 43, 45, 47 | V_CNDMASK_B32, V_ADD_F32, V_SUB_F32, V_SUBREV_F32, V_MUL_LEGACY_F32, V_MAX_F32, V_MAC_F32, V_ADD_NC_U32, V_FMAC_F32, V_FMAAK_F32, V_CVT_PKRTZ_F16_F32 |
| VOP1 | 0, 1, 6, 8, 37, 39, 42, 46 | V_NOP, V_MOV_B32, V_CVT_F32_U32, V_CVT_I32_F32, V_EXP_F32, V_LOG_F32, V_RCP_F32, V_RSQ_F32 |
| VOPC | 1, 2, 3, 4 | V_CMP_LT_F32, V_CMP_EQ_F32, V_CMP_LE_F32, V_CMP_GT_F32 |
| VOP3 only | 331, 343, 361, 838 | V_FMA_F32, V_MED3_F32, V_MUL_LO_U32, V_LSHL_ADD_U32 |
| VINTRP | 0, 1, 2 | V_INTERP_P1_F32, V_INTERP_P2_F32, V_INTERP_MOV_F32 |
| MUBUF | 14, 15 | BUFFER_LOAD_DWORDX4, BUFFER_LOAD_DWORDX3 |
| MIMG | 0, 8, 32 | IMAGE_LOAD, IMAGE_STORE, IMAGE_SAMPLE |
| EXP | (one) | EXPORT |

Source: public: RDNA 2, chapter 12 and the opcode tables of chapter 13; V_MAC_F32 from RDNA 1
(below); observed: the listings.
Used by: `tempo_shader::isa::Op`.

## The opcodes Bink's pixel programs add

| Format | Opcode | Instruction |
|---|---|---|
| SOP2 | 21 | S_ANDN2_B64 (D = S0 & ~S1; SCC = D != 0) |
| VOPC | 17 | V_CMPX_LT_F32 (EXEC = S0 < S1, per lane; in RDNA 2 a V_CMPX writes EXEC and not VCC) |
| MIMG | 39 | IMAGE_SAMPLE_LZ (a sample at mip 0: no LOD from derivatives) |

Source: public: RDNA 2, the opcode tables of chapter 13 (SOP2, VOPC, MIMG) and the VOPC
descriptions ("EXEC[threadId] = (S0 < S1)"); observed: the listings of the two pixel programs
Bink binds after A (`local/census/loading-screen-*/programs`, GDK `dxc -dumpbin`).
Used by: `tempo_shader::isa::Op`.

## The opcodes Bink's compute programs add

| Format | Opcode | Instruction |
|---|---|---|
| SOPP | 8 | S_CBRANCH_EXECZ (branch if EXEC is 0) |
| VOP2 | 8 | V_MUL_F32 (D = S0 * S1) |
| VOP1 | 33 | V_TRUNC_F32 (the integer part, toward zero) |
| VOP1 | 51 | V_SQRT_F32 |
| VOP1 | 54 | V_COS_F32 (D = cos(S0 * 2 * PI): the argument is in turns) |
| VOPC | 12 | V_CMP_NLE_F32 (D = !(S0 <= S1): true if either is NaN) |
| VOPC | 18, 19, 20 | V_CMPX_EQ_F32, V_CMPX_LE_F32, V_CMPX_GT_F32 |
| VOPC | 21 | V_CMPX_LG_F32 (S0 <> S1: ordered, false if either is NaN) |
| VOPC | 29 | V_CMPX_NEQ_F32 (!(S0 == S1): true if either is NaN) |
| VOPC | 212 | V_CMPX_GT_U32 |

In VOP3 form an instruction's OMOD scales a float result before the clamp: 1 multiplies it by 2,
2 by 4, 3 by 0.5 (the listings print `mul:2` and `div:2`).

Source: public: RDNA 2, the opcode tables of chapter 13 (SOPP, VOP1, VOP2, VOPC), chapter 12's
descriptions of those instructions, and the VOP3 field OMOD ("Output modifier for the result:
0 = no modifier, 1 = multiply by 2, 2 = multiply by 4, 3 = divide by 2"); observed: the listings
of the two compute programs Bink binds after A (`local/census/loading-screen-*/programs`), whose
words decode to these mnemonics.
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate` (OMOD).

## The opcodes a dither pixel program adds

| Format | Opcode | Instruction |
|---|---|---|
| SOP2 | 30 | S_LSHL_B32 (D = S0 << S1[4:0]; SCC = D != 0) |
| VOP2 | 27 | V_AND_B32 (D = S0 & S1) |
| VOP1 | 2 | V_READFIRSTLANE_B32 (an SGPR D = S0 of the first lane in EXEC, or of lane 0 if EXEC is 0) |
| VOPC | 5 | V_CMP_LG_F32 (S0 <> S1: ordered, false if either is NaN) |
| VOP3 only | 330 | V_BFI_B32 (D = (S0 & S1) \| (~S0 & S2): S1's bits where S0 has ones, S2's elsewhere) |

The program writes `v_bfi_b32 v16, 0x7fffffff, 1.0, v6`, 1.0 with the sign of `v6`.

Source: public: RDNA 2, the opcode tables of chapter 13 (SOP2, VOP1, VOP2, VOPC, VOP3) and chapter
12's descriptions of those instructions; observed: the listing of the pixel program
f99fa1c9d7a94512, bound after A (GDK `dxc -dumpbin`), whose words decode to these mnemonics.
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate`.

## The opcodes the first program of the 3D rendering adds

| Format | Opcode | Instruction |
|---|---|---|
| VOP1 | 7 | V_CVT_U32_F32 (D = S0 as an unsigned integer, saturated: 0 for NaN or below, 0xffffffff from 2^32) |
| VOPC | 210 | V_CMPX_EQ_U32 (S0 == S1 unsigned, written to VCC and EXEC) |
| VOP3 only | 879 | V_LSHL_OR_B32 (D = (S0 << S1[4:0]) \| S2) |

The program converts coordinates to integers, packs two of them into one word and keeps the lanes
whose word equals another.

Source: public: RDNA 2, the opcode tables of chapter 13 (VOP1, VOPC, VOP3) and chapter 12's
descriptions of those instructions; observed: the program ca26d75ef68e65fb, whose
`V_CVT_U32_F32` at 0xe4 stopped `tempo run` as the title's 3D rendering began, and its listing
(`tempo translate`), whose words decode to these mnemonics at 0xe4..0x134.
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate`.

## The console still has V_MAC_F32, VOP2 opcode 31, which RDNA 2 lists as removed

RDNA 2 lists V_MAC_F32 among the instructions removed ("replaced by FMA equivalents"), but the
listings decode VOP2 opcode 31 as `v_mac_f32`, three times in the compute program. RDNA 1 gives
it as opcode 31: D.f32 = S0.f32 * S1.f32 + D.f32, "Multiply two single-precision floats and
accumulate with destination". Whether the product is rounded before the add is not stated there:
not verified.
Source: public: RDNA 2, "Instruction Changes"; RDNA 1, the VOP2 opcode table (its descriptions
are printed one row below their opcode); observed: the listings.
Used by: `tempo_shader::isa::Op::VMacF32`.

## `v_nop_xbox_data` is V_NOP in VOP3 form, carrying a literal: three words that do nothing

Each program begins with two instructions the listing names `v_nop_xbox_data`: a first word with
bits [31:26] = 110101 and opcode 384 (VOP1's V_NOP, 0, plus 0x180), a second whose SRC2 field is
255, and a literal word. The other fields carry data (the `HASH` digest's bytes,
docs/notes/shader-container.md). V_NOP does nothing.
Source: public: RDNA 2, section 12.8.1 and the VOP1 table (V_NOP, "Do nothing"); observed: the
listings.
Used by: `tempo_shader::isa::decode`.

## The opcodes the first mesh program adds

| Format | Opcode | Instruction |
|---|---|---|
| SOP2 | 2 | S_ADD_I32 (D = S0 + S1; SCC = signed overflow) |
| SOP2 | 10, 11 | S_CSELECT_B32, S_CSELECT_B64 (D = SCC ? S0 : S1) |
| SOP2 | 17, 19 | S_OR_B64, S_XOR_B64 (SCC = D != 0) |
| SOP2 | 38 | S_MUL_I32 (D = S0 * S1, the low 32 bits) |
| SOP2 | 39 | S_BFE_U32 (D = (S0 >> S1[4:0]) & ((1 << S1[22:16]) - 1); SCC = D != 0) |
| SOPK | 15 | S_ADDK_I32 (D = D + SIMM16, sign-extended; SCC = signed overflow) |
| SOPK | 21 | S_SETREG_IMM32_B32 (a literal's low bits into a hardware register: SIMM16 = size [15:11] minus one, offset [10:6], register [5:0]) |
| SOP1 | 29 | S_BITSET1_B32 (D[S0[4:0]] = 1) |
| SOP1 | 36 | S_AND_SAVEEXEC_B64 (D = EXEC; EXEC = S0 & EXEC; SCC = EXEC != 0) |
| SOPC | 8, 9, 10 | S_CMP_GT_U32, S_CMP_GE_U32, S_CMP_LT_U32 (SCC = S0 > S1, >=, < unsigned) |
| SOPP | 10 | S_BARRIER (waits for every wave of the group) |
| SOPP | 16 | S_SENDMSG (sends message SIMM16[3:0], with M0) |
| VOP2 | 22, 26 | V_LSHRREV_B32, V_LSHLREV_B32 (D = S1 >> S0[4:0], S1 << S0[4:0]) |
| VOP1 | 56 | V_BFREV_B32 (D = S0's bits reversed) |
| VOPC | 194, 195, 196, 197 | V_CMP_EQ_U32, V_CMP_LE_U32, V_CMP_GT_U32, V_CMP_NE_U32 (unsigned, to VCC or, in VOP3 form, an SGPR pair) |
| VOP3 only | 323 | V_MAD_U32_U24 (D = S0[23:0] * S1[23:0] + S2) |
| VOP3 only | 328 | V_BFE_U32 (D = (S0 >> S1[4:0]) & ((1 << S2[4:0]) - 1)) |
| VOP3 only | 869, 870 | V_MBCNT_LO_U32_B32, V_MBCNT_HI_U32_B32 (D = S1 + the bits of S0 set below the lane, in a 64-bit mask's low and high halves) |
| VOP3 only | 882 | V_OR3_B32 (D = S0 \| S1 \| S2) |
| MUBUF | 12, 13 | BUFFER_LOAD_DWORD, BUFFER_LOAD_DWORDX2 |
| MTBUF | 1, 3 | TBUFFER_LOAD_FORMAT_XY, TBUFFER_LOAD_FORMAT_XYZW (two or four components, converted from the instruction's data format) |

The two data formats the program's typed loads name, of the manual's buffer data formats:

| FORMAT | Data format |
|---|---|
| 24 | 16_16_SNORM: two 16-bit signed normalized components, x in the low half |
| 56 | 8_8_8_8_UNORM: four 8-bit unsigned normalized components, x in the low byte |

The program `57da390ce16ade12` builds its thread's index with the two V_MBCNT (with S0 = -1 they
give the lane's index in its wave, the manual's own example) and S_BFE_U32 of s3, counts the
passes of a loop with S_ADD_I32, picks masks with S_CSELECT_B64 and its OR and XOR, reads its
vertex's attributes with the typed loads, and sends its counts with S_SENDMSG message 9
(`GS_ALLOC_REQ`, see translation.md). Its S_SETREG_IMM32_B32 writes hardware registers 20 and 21,
`FLAT_SCRATCH_LO` and `FLAT_SCRATCH_HI`, the scratch memory's address, in a program that uses no
scratch. Its last S_AND_SAVEEXEC_B64 names one SGPR pair as both S0 and D: the mask is read
before the old EXEC is written over it, as an instruction's sources are.

Source: public: RDNA 2, the opcode tables of chapter 13 (SOP2, SOPK, SOP1, SOPC, SOPP, VOP2,
VOP1, VOPC, VOP3, MUBUF, MTBUF), chapter 12's descriptions of those instructions, table 16
("Hardware Register Values") and the MTBUF format's fields, the buffer data formats of
section 8.2.8 (table 47), and section 12.5.1 ("Send Message"); observed: the program's listing
(GDK `dxc -dumpbin`), whose words decode to these mnemonics, and the run that stopped at its
pipeline.
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate`.

## The opcodes the first mesh pipeline's pixel program adds

| Format | Opcode | Instruction |
|---|---|---|
| SOP1 | 11 | S_BREV_B32 (D = S0's bits reversed) |
| SOPC | 4 | S_CMP_LT_I32 (SCC = S0 < S1 signed) |
| VOP2 | 15 | V_MIN_F32 (D = min(S0, S1)) |
| VOP1 | 17, 18, 19, 20 | V_CVT_F32_UBYTE0 to 3 (D = byte 0 to 3 of S0, as a float) |
| VOP1 | 32 | V_FRACT_F32 (D = S0 - floor(S0), DX's fract: fract(-1.2) = 0.8) |
| VOPC | 6 | V_CMP_GE_F32 (S0 >= S1, to VCC) |

The program `211211b9d629981a`, bound with the first mesh program, builds its sampler's third
dword with S_BREV_B32 of an inline constant and reads colours packed in bytes.

Source: public: RDNA 2, the opcode tables of chapter 13 (SOP1, SOPC, VOP2, VOP1, VOPC) and
chapter 12's descriptions of those instructions; observed: the program's listing (GDK
`dxc -dumpbin`), whose words decode to these mnemonics, and the run that stopped at its first
undecoded word, S_BREV_B32 at 0x54.
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate`.

## A write to NULL is discarded, and V_RCP_IFLAG_F32 is a reciprocal

| Format | Opcode | Instruction |
|---|---|---|
| VOP1 | 43 | V_RCP_IFLAG_F32 (D = 1.0 / S0, as V_RCP_F32; only the exception it signals differs) |

NULL (scalar code 125) as a destination takes the write and keeps nothing: "Reads return zero,
writes are discarded". The pixel program `211211b9d629981a` writes it with `s_mov_b32 null, 0` at
0x380, and `7bcf3eeb71d50742` has V_RCP_IFLAG_F32 at 0x98.

Source: public: RDNA 2, table 20 (NULL) and the VOP1 table and description of V_RCP_IFLAG_F32
("D.f = 1.0 / S0.f"); observed: the two programs' listings (GDK `dxc -dumpbin`).
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate` (`write_s`).

## The opcodes of the compute programs after the first mesh pipeline

| Format | Opcode | Instruction |
|---|---|---|
| VOPC | 129 | V_CMP_LT_I32 (S0 < S1 signed) |
| VOPC | 213 | V_CMPX_NE_U32 (S0 != S1 unsigned, to EXEC) |
| VOP3 | 864 | V_READLANE_B32 (an SGPR D = S0 of the lane S1 % 64, whatever EXEC) |
| MIMG | 36 | IMAGE_SAMPLE_L (a sample at the level given after the coordinates) |
| DS | 53 | DS_SWIZZLE_B32 (each lane reads another's S0; nothing in LDS) |

`DS_SWIZZLE_B32` takes its source from ADDR and writes VDST: `ds_swizzle_b32 v19, v0
offset:1055` is D8D4041F 13000000. Its offset picks a mode: below 0x8000, each lane `i` of a group
of 32 reads lane `(((i & 0x1f) & and) | or) ^ xor` of that group, with `and` = offset[4:0], `or` =
offset[9:5] and `xor` = offset[14:10]; a lane out of EXEC gives 0. The programs use xor masks 1, 2,
8, 9, 16 and 18 with `and` 0x1f.

Source: public: RDNA 2, the opcode tables of chapter 13 (VOPC, VOP3, MIMG, DS), table 54 (the LDS
instruction fields), section 12.13.1 (DS_SWIZZLE_B32's modes and pseudocode) and the VOP3
description of V_READLANE_B32 ("Lane is S1 % (32 if wave32, 64 if wave64). Ignores exec mask.");
observed: the listings of `c7e49af0a6313bc9` and `28e627a30d282d75` (GDK `dxc -dumpbin`), whose
words decode to these mnemonics.
Used by: `tempo_shader::isa::{Op, Form::Ds}`, `tempo_shader::translate`.

## The opcodes of the compute program that writes BC3 blocks

| Format | Opcode | Instruction |
|---|---|---|
| VOP1 | 35 | V_RNDNE_F32 (to the nearest integer, halves to even) |
| VOP1 | 67 | V_MOVRELS_B32 (D = the VGPR M0 past S0) |
| VOP2 | 19 | V_MIN_U32 |
| VOP2 | 20 | V_MAX_U32 |
| VOP2 | 29 | V_XOR_B32 |
| VOP2 | 38 | V_SUB_NC_U32 (S0 - S1, no carry) |
| VOP2 | 40 | V_ADD_CO_CI_U32 (S0 + S1 + VCC's bit; the carry out to VCC) |
| VOPC | 193 | V_CMP_LT_U32 |
| VOPC | 209 | V_CMPX_LT_U32 (to EXEC) |
| VOP3 | 337 | V_MIN3_F32 |
| VOP3 | 339 | V_MIN3_U32 |
| VOP3 | 340 | V_MAX3_F32 |
| VOP3 | 839 | V_ADD_LSHL_U32 ((S0 + S1) << S2[4:0]) |
| VOP3 | 877 | V_ADD3_U32 (S0 + S1 + S2) |
| VOP3 | 881 | V_AND_OR_B32 ((S0 & S1) | S2) |
| MIMG | 71 | IMAGE_GATHER4_LZ (one channel of 2 x 2 texels at level 0) |
| MIMG | 87 | IMAGE_GATHER4_LZ_O (the same, with offsets) |

A gather's DMASK names the one channel it reads, and it returns four values whatever the mask:
`image_gather4_lz v[38:41], v[7:8], s[8:15], s[0:3] dmask:0x2` is F11C0208 00022607. An `_O` form's
first address VGPR holds the offsets, six signed bits each, x in bits 5:0 and y in 13:8, before
the coordinates: `image_gather4_lz_o v[2:5], v[6:8], ... dmask:0x8` is F15C0808 00020206.
`v_movrels_b32 v37, v92` is 7E4A875C; the program sets M0 to `s0 - 1` to `s0 - 4` before such moves
from v92, v108 and v124. `V_ADD_CO_CI_U32` in VOP2 reads its carry from VCC and writes it there:
`v_add_co_ci_u32 v13, vcc, v22, v13, vcc` is 501A1B16.

Source: public: "RDNA 2", the opcode tables of chapter 13 (VOP1, VOP2, VOPC, VOP3, MIMG) and their
descriptions (V_MOVRELS_B32: "addr = VGPR address appearing in instruction SRC0 field; addr +=
M0.u"; V_ADD_CO_CI_U32's carry; V_ADD_LSHL_U32: "Add and then logical shift left the result"),
table 40 (a gather reads one component, "4 instructions to read RGBA"), section 8.2.5 (the offset
dword: "X=[5:0], Y=[13:8], and Z=[21:16]", sent before the other addresses); observed: the listing
of `bf579e354dab795c` (GDK `dxc -dumpbin`), whose words decode to these mnemonics.
Used by: `tempo_shader::isa::Op`, `tempo_shader::translate`.

## The opcodes later compute programs add

| Format | Opcode | Instruction |
|---|---|---|
| SOP2 | 3 | S_SUB_I32 (D = S0 - S1; SCC the signed overflow) |
| SOPK | 11, 13 | S_CMPK_GT_U32, S_CMPK_LT_U32 (SCC = S0 > or < the immediate, zero-extended) |
| VOP1 | 5 | V_CVT_F32_I32 |
| VOP1 | 66 | V_MOVRELD_B32 (the VGPR M0 past D = S0) |
| VOP1 | 101 | V_SWAP_B32 (D and S0, both VGPRs, exchange values) |
| VOP2 | 28 | V_OR_B32 |
| VOPC | 22 | V_CMPX_GE_F32 |
| VOPC | 198 | V_CMP_GE_U32 |
| VOP3 | 321 | V_MAD_F32 (D = S0 * S1 + S2, the product rounded first, as V_MAC_F32) |

The program 44a4d87a64d97df9 stopped the decoder at word 7E6C8502 (`v_movreld_b32 v54, v2`) and
at D541001A, a VOP3 of opcode 321 writing v26; `tempo survey` then listed the others at once.
The program b90c6e708a8858b1 adds `7E08CB02` (`v_swap_b32 v4, v2`) and `7D8C4515`
(`v_cmp_ge_u32 vcc, v21, v34`).

A VOP1, VOP2 or VOPC whose first source field is 249 is in SDWA form: a second word follows, with
the first source in bits 7:0 (an SGPR if bit 23 is set, else a VGPR), DST_SEL in 10:8 (0 to 3
a byte, 4 and 5 a half, 6 the whole), DST_UNUSED in 12:11 (0 pads with zeros, 1 sign-extends,
2 keeps the rest), CLMP in 13, OMOD in 15:14, SRC0_SEL in 18:16, then SRC0_SEXT, SRC0_NEG and
SRC0_ABS in 19 to 21. The program's `7E060EF9 00060303` converts v3 to an unsigned integer and
writes its low byte to v3's byte 3, the rest zero. Fields 233, 234 and 250 are the DPP forms,
which also take a second word.

The code ends at an S_ENDPGM past every branch target before it: the same program's code is
followed by a second S_ENDPGM and a table of words 0x10, 0, 1, 2, ..., which are not
instructions.

Source: public: "RDNA 2", the VOP_SDWA and VOP_DPP microcode formats (the fields above) and the
source operand codes (249 SDWA, 250 DPP16, 233 and 234 DPP8), the opcode tables of chapter 13
(SOP2, SOPK, VOP1, VOP2, VOPC, VOP3) and their descriptions (V_MOVRELD_B32: "addr = VGPR
address appearing in instruction DST field; addr += M0.u; VGPR[laneId][addr] = S0"; V_MAD_F32: "D.f = S0.f * S1.f + S2.f"; the SOPK compares); larp's
decoder (`crates/larp-shader`, GPL-3.0-or-later) names these words the same; observed: the
words above and the table after the code, from the program the run saved.
Used by: `tempo_shader::isa::{Op, decode, survey, Sdwa}`, `tempo_shader::translate`, `tempo survey`.

## S_MIN_I32

SOP2 opcode 6 is S_MIN_I32: D = the smaller of S0 and S1 as signed integers, SCC = 1 when S0 is
the smaller (D = S0). Over the programs a run of the 3D rendering saved, `tempo survey` found
it in one, 334c8517286f3a33 at byte 0x40: `8315FF00 00000061`, `s_min_i32 s21, s0, 0x61`, followed
by `BF048115`, `s_cmp_lt_i32 s21, 1`.

Source: public: "RDNA 2", the SOP2 opcode table of chapter 13 and S_MIN_I32's description; larp's
decoder (`crates/larp-shader/src/gfx10/opcodes.rs`, GPL-3.0-or-later) names opcode 6 the same;
observed: the words above, from the program the run saved (`tempo survey`, 2026-12-08).
Used by: `tempo_shader::isa::Op::SMinI32`, `tempo_shader::translate`.

## IMAGE_LOAD_MIP

MIMG opcode 1 is IMAGE_LOAD_MIP: IMAGE_LOAD at the mip level given in the address VGPR after the
coordinates (x, y, then the level for a 2D image). A run of the 3D rendering with the save
stopped the decoder in the compute program f3ab70efaa2dbe86 at byte 0x90, at the word `F0041F08`
(`image_load_mip v[2:5], v[0:2], s[8:15] dmask:0xf dim:2D unorm`), a load from the texture `t71`
that the program then writes to the unordered access view `u6` with `image_store`. The
translation is `Texture2D.Load(int3(x, y, level))`, whose last component is the mip level.

Source: public: "RDNA 2", the MIMG opcode table of chapter 13 (1 is IMAGE_LOAD_MIP, a load "from
user-specified miplevel in resource view"), table 42 ("Image Opcodes with No Sampler": `load_mip`
of a 2D image takes x, y and mipid); HLSL's `Texture2D.Load` (Microsoft Learn: "the last
component specifies the mipmap level"); observed: the word above, from the program the run saved
(2026-12-08).
Used by: `tempo_shader::isa::Op::ImageLoadMip`, `tempo_shader::translate`.

## V_SIN_F32, V_FMA_LEGACY_F32 and S_CMPK_EQ_I32

| Format | Opcode | Instruction |
|---|---|---|
| SOPK | 3 | S_CMPK_EQ_I32 (SCC = S0 == the immediate, sign-extended) |
| VOP1 | 53 | V_SIN_F32 (D = sin(S0 * 2 * PI): the argument is in turns, as V_COS_F32's) |
| VOP3 | 320 | V_FMA_LEGACY_F32 (D = S0 * S1 + S2, where 0 times anything is 0) |

A run of the 3D rendering stopped the decoder in the pixel program 7af8b29aa0bbea69 at byte 0xcc,
at `7E126B09` (`v_sin_f32 v9, v9`); `tempo survey` then found the other two in the same program:
`D540800B 23CA1503` at 0xd4, a VOP3 of opcode 320 writing v11 with its clamp bit set, and
`B1820400` at 0x468 (`s_cmpk_eq_i32 s2, 0x400`). The legacy rule makes the sum S2 when either
factor is 0, whatever the other is (an infinity or NaN included); the translation is
`mad_legacy`, which says so.

Source: public: "RDNA 2", the opcode tables of chapter 13 (SOPK 3 is S_CMPK_EQ_I32; VOP1 53 is
V_SIN_F32, "D.f = sin(S0.f * 2 * PI)"; VOP3 320 is V_FMA_LEGACY_F32, "D.f = S0.f * S1.f + S2.f.
// DX9 rules, 0.0 * x = 0.0"); observed: the words above, from the program the run saved
(`tempo survey`, 2026-12-08).
Used by: `tempo_shader::isa::Op::{SCmpkEqI32, VSinF32, VFmaLegacyF32}`, `tempo_shader::translate`.

## V_CMP_NGE_F32, and V_CNDMASK_B32's float modifiers

VOPC opcode 9 is V_CMP_NGE_F32: D = !(S0 >= S1), true when either is NaN. V_CNDMASK_B32 in VOP3
takes the float modifiers on its two sources, which on a 32-bit float only touch the sign: ABS
clears it, NEG then flips it, so the instruction picks between a value and its negation or
absolute value. The pixel program ddcf4ecccc3263ce stopped the decoder at `7C120CFF 80000000`
(`v_cmp_nge_f32 vcc, -0.0, v6`, the literal -0.0) at byte 0xd0; its translation then stopped at
byte 0x60, a VOP3 `v_cndmask_b32 v1, -v1, v1, vcc`. The translation applies the modifiers to the
bits (`x & 0x7fffffff`, then `x ^ 0x80000000`).

Source: public: "RDNA 2", the VOPC opcode table of chapter 13 (9 is V_CMP_NGE_F32, "D[threadId] =
!(S0 >= S1) // With NAN inputs this is not the same operation as <") and V_CNDMASK_B32's
description ("Floating-point modifiers are valid for this instruction if S0.u and S1.u are 32-bit
floating point values. This instruction is suitable for negating or taking the absolute value of
a floating-point value."); observed: the words above, from the program the run saved
(2026-12-08).
Used by: `tempo_shader::isa::Op::VCmpNgeF32`, `tempo_shader::translate`.

## An LDS address past the program's allocation reads 0 and drops the write

A DS instruction's address is checked against the LDS the program was given (`LDS_SIZE` of
`COMPUTE_PGM_RSRC2`, in granules of 512 bytes, `native::ComputeIo::lds_bytes`): past it a read
returns 0 and a write is discarded. The title's CS_SortRayTiles (a1bf269d5b19f025, 2560 bytes of
LDS, dispatched as 32 groups, one list each) builds the address of its bins from the thread's index
across the dispatch, `256 g + t` (0x24, `v_lshl_add_u32 v7, s6, 8, v0`; s6 the group's id), times
4 (0x40): it clears and reads its bins at bytes `1024 g + 4 t` (0x54, 0x12c) and writes their
starts at `2304 + 1024 (g - 1) + 4 t` (0x268). From group 1 on some of those lie past the 2560
bytes, from group 3 on all of them. Groups past the first store nothing (each thread's share of
the list is empty there), but on the host their accesses past the allocation reached the dwords
the translation keeps after the program's (the two halves' exchange) and past the array: with it
translated, a run showed rows of light blocks in the night sky that its replacement does not
(2026-12-12).

Source: public: "RDNA 2", section 3.6.1 "Out-of-Range behavior", LDS ("If the LDS-ADDRESS is
out-of-range (addr < 0 or > (MIN(lds_size, m0)): Writes out-of-range are discarded [...] Reads
return the value zero."); observed: the program's listing (`tempo shader-info --disasm`) and the
run above.
Used by: `tempo_shader::emit::held` (`group_made_lds`), `tempo_shader::emit::lower` (`Lower::ds`).
