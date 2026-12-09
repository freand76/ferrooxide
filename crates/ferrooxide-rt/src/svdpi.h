/* svdpi.h: the DPI-C interface of IEEE 1800-2017 annex I, as ferrooxide provides it.
 * Types and the functions the simulator implements; others of annex I are not declared. */
#ifndef SVDPI_H
#define SVDPI_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stdint.h>

#define SV_PACKED_DATA_NELEMS(WIDTH) (((WIDTH) + 31) >> 5)

/* scalar values */
#define sv_0 0
#define sv_1 1
#define sv_z 2
#define sv_x 3

typedef uint8_t svScalar;
typedef svScalar svBit;
typedef svScalar svLogic;

/* packed vectors: 32 bits per element, the least significant first */
typedef uint32_t svBitVecVal;
typedef struct t_vpi_vecval {
    uint32_t aval;
    uint32_t bval;
} s_vpi_vecval, *p_vpi_vecval;
typedef s_vpi_vecval svLogicVecVal;

typedef void *svScope;
typedef void *svOpenArrayHandle;

const char *svDpiVersion(void);

svBit svGetBitselBit(const svBitVecVal *s, int i);
svLogic svGetBitselLogic(const svLogicVecVal *s, int i);
void svPutBitselBit(svBitVecVal *d, int i, svBit s);
void svPutBitselLogic(svLogicVecVal *d, int i, svLogic s);
void svGetPartselBit(svBitVecVal *d, const svBitVecVal *s, int i, int w);
void svGetPartselLogic(svLogicVecVal *d, const svLogicVecVal *s, int i, int w);
void svPutPartselBit(svBitVecVal *d, const svBitVecVal s, int i, int w);
void svPutPartselLogic(svLogicVecVal *d, const svLogicVecVal s, int i, int w);

#ifdef __cplusplus
}
#endif

#endif
