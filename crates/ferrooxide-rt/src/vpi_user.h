/* vpi_user.h and sv_vpi_user.h (IEEE 1800-2017 annexes K and M): what ferrooxide provides.
 * Objects: modules (instances), nets and variables, their elements (an index of an unpacked
 * array), iterators. Values are read and written (deposit, force, release) from foreign code
 * running inside a DPI-C call. */
#ifndef VPI_USER_H
#define VPI_USER_H

#include <stdarg.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef int32_t PLI_INT32;
typedef uint32_t PLI_UINT32;
typedef int16_t PLI_INT16;
typedef uint16_t PLI_UINT16;
typedef char PLI_BYTE8;
typedef unsigned char PLI_UBYTE8;
typedef int64_t PLI_INT64;
typedef uint64_t PLI_UINT64;

typedef PLI_UINT32 *vpiHandle;

/* object types */
#define vpiAlways 1
#define vpiConstant 7
#define vpiFunction 20
#define vpiIntegerVar 25
#define vpiIterator 27
#define vpiMemory 29
#define vpiMemoryWord 30
#define vpiModule 32
#define vpiNamedBegin 33
#define vpiNamedEvent 34
#define vpiNet 36
#define vpiNetBit 37
#define vpiOperation 39
#define vpiParameter 41
#define vpiPartSelect 42
#define vpiPort 44
#define vpiRealVar 47
#define vpiSysFuncCall 56
#define vpiSysTaskCall 57
#define vpiReg 48
#define vpiRegBit 49
#define vpiTask 59
#define vpiTimeVar 63
#define vpiUserSystf 67
#define vpiVarSelect 68
#define vpiBitSelect 106
#define vpiCallback 107
#define vpiNetArray 114
#define vpiRange 115
#define vpiRegArray 116
#define vpiGenScopeArray 133
#define vpiGenScope 134

/* relations */
#define vpiLeftRange 79
#define vpiParent 81
#define vpiRightRange 83
#define vpiScope 84
#define vpiSysTfCall 85
#define vpiArgument 89
#define vpiLowConn 104
#define vpiHighConn 103
#define vpiInternalScope 92
#define vpiVariables 100

/* properties */
#define vpiUndefined (-1)
#define vpiType 1
#define vpiName 2
#define vpiFullName 3
#define vpiSize 4
#define vpiFile 5
#define vpiLineNo 6
#define vpiDirection 20
#define vpiPortIndex 29
#define vpiConstType 40
#define vpiLocalParam 70
#define vpiDecConst 1
#define vpiRealConst 2
#define vpiBinaryConst 3
#define vpiOctConst 4
#define vpiHexConst 5
#define vpiStringConst 6
#define vpiIntConst 7
#define vpiFuncType 44
#define vpiSysFuncType vpiFuncType
#define vpiIntFunc 1
#define vpiRealFunc 2
#define vpiTimeFunc 3
#define vpiSizedFunc 4
#define vpiSizedSignedFunc 5
#define vpiUserDefn 45
#define vpiTopModule 7
#define vpiCellInstance 8
#define vpiDefName 9
#define vpiTimeUnit 11
#define vpiTimePrecision 12
#define vpiScalar 17
#define vpiVector 18
#define vpiArray 28
#define vpiSigned 65

/* value formats */
#define vpiBinStrVal 1
#define vpiOctStrVal 2
#define vpiDecStrVal 3
#define vpiHexStrVal 4
#define vpiScalarVal 5
#define vpiIntVal 6
#define vpiRealVal 7
#define vpiStringVal 8
#define vpiVectorVal 9
#define vpiStrengthVal 10
#define vpiTimeVal 11
#define vpiObjTypeVal 12
#define vpiSuppressVal 13
#define vpiShortIntVal 14
#define vpiLongIntVal 15
#define vpiShortRealVal 16
#define vpiRawTwoStateVal 17
#define vpiRawFourStateVal 18

/* scalar values */
#define vpi0 0
#define vpi1 1
#define vpiZ 2
#define vpiX 3
#define vpiH 4
#define vpiL 5
#define vpiDontCare 6

/* vpi_put_value flags */
#define vpiNoDelay 1
#define vpiInertialDelay 2
#define vpiTransportDelay 3
#define vpiPureTransportDelay 4
#define vpiForceFlag 5
#define vpiReleaseFlag 6
#define vpiCancelEvent 7
#define vpiReturnEvent 0x1000

/* time types */
#define vpiScaledRealTime 1
#define vpiSimTime 2
#define vpiSuppressTime 3

/* vpi_control */
#define vpiStop 66
#define vpiFinish 67
#define vpiReset 68
#define vpiSetInteractiveScope 69

/* vpi_chk_error levels */
#define vpiNotice 1
#define vpiWarning 2
#define vpiError 3
#define vpiSystem 4
#define vpiInternal 5

/* callback reasons */
#define cbValueChange 1
#define cbStmt 2
#define cbForce 3
#define cbRelease 4
#define cbAtStartOfSimTime 5
#define cbReadWriteSynch 6
#define cbReadOnlySynch 7
#define cbNextSimTime 8
#define cbAfterDelay 9
#define cbEndOfCompile 10
#define cbStartOfSimulation 11
#define cbEndOfSimulation 12
#define cbError 13
#define cbTchkViolation 14
#define cbStartOfSave 15
#define cbEndOfSave 16
#define cbStartOfRestart 17
#define cbEndOfRestart 18
#define cbStartOfReset 19
#define cbEndOfReset 20
#define cbEnterInteractive 21
#define cbExitInteractive 22
#define cbInteractiveScopeChange 23
#define cbUnresolvedSystf 24
#define cbAssign 25
#define cbDeassign 26
#define cbDisable 27
#define cbPLIError 28
#define cbSignal 29
#define cbNBASynch 30
#define cbAtEndOfSimTime 31

/* SystemVerilog object types (sv_vpi_user.h) */
#define vpiPackage 600
#define vpiInstance 745
#define vpiInterface 601
#define vpiProgram 602
#define vpiLongIntVar 610
#define vpiShortIntVar 611
#define vpiIntVar 612
#define vpiShortRealVar 613
#define vpiByteVar 614
#define vpiClassVar 615
#define vpiStringVar 616
#define vpiEnumVar 617
#define vpiStructVar 618
#define vpiUnionVar 619
#define vpiBitVar 620
#define vpiClassObj 621
#define vpiChandleVar 622
#define vpiPackedArrayVar 623
#define vpiPacked 630
#define vpiLogicVar vpiReg
#define vpiArrayVar vpiRegArray
#define vpiArrayNet vpiNetArray

typedef struct t_vpi_time {
  PLI_INT32 type;
  PLI_UINT32 high, low;
  double real;
} s_vpi_time, *p_vpi_time;

typedef struct t_vpi_delay {
  struct t_vpi_time *da;
  PLI_INT32 no_of_delays;
  PLI_INT32 time_type;
  PLI_INT32 mtm_flag;
  PLI_INT32 append_flag;
  PLI_INT32 pulsere_flag;
} s_vpi_delay, *p_vpi_delay;

#ifndef VPI_VECVAL
#define VPI_VECVAL
typedef struct t_vpi_vecval {
  PLI_UINT32 aval, bval;
} s_vpi_vecval, *p_vpi_vecval;
#endif

typedef struct t_vpi_strengthval {
  PLI_INT32 logic;
  PLI_INT32 s0, s1;
} s_vpi_strengthval, *p_vpi_strengthval;

typedef struct t_vpi_value {
  PLI_INT32 format;
  union {
    PLI_BYTE8 *str;
    PLI_INT32 scalar;
    PLI_INT32 integer;
    double real;
    struct t_vpi_time *time;
    struct t_vpi_vecval *vector;
    struct t_vpi_strengthval *strength;
    PLI_BYTE8 *misc;
  } value;
} s_vpi_value, *p_vpi_value;

typedef struct t_cb_data {
  PLI_INT32 reason;
  PLI_INT32 (*cb_rtn)(struct t_cb_data *);
  vpiHandle obj;
  p_vpi_time time;
  p_vpi_value value;
  PLI_INT32 index;
  PLI_BYTE8 *user_data;
} s_cb_data, *p_cb_data;

/* vpiDirection */
#define vpiInput 1
#define vpiOutput 2
#define vpiInout 3
#define vpiMixedIO 4
#define vpiNoDirection 5

/* vpi_register_systf */
#define vpiSysTask 1
#define vpiSysFunc 2

typedef struct t_vpi_systf_data {
  PLI_INT32 type;
  PLI_INT32 sysfunctype;
  PLI_BYTE8 *tfname;
  PLI_INT32 (*calltf)(PLI_BYTE8 *);
  PLI_INT32 (*compiletf)(PLI_BYTE8 *);
  PLI_INT32 (*sizetf)(PLI_BYTE8 *);
  PLI_BYTE8 *user_data;
} s_vpi_systf_data, *p_vpi_systf_data;

typedef struct t_vpi_vlog_info {
  PLI_INT32 argc;
  PLI_BYTE8 **argv;
  PLI_BYTE8 *product;
  PLI_BYTE8 *version;
} s_vpi_vlog_info, *p_vpi_vlog_info;

typedef struct t_vpi_error_info {
  PLI_INT32 state;
  PLI_INT32 level;
  PLI_BYTE8 *message;
  PLI_BYTE8 *product;
  PLI_BYTE8 *code;
  PLI_BYTE8 *file;
  PLI_INT32 line;
} s_vpi_error_info, *p_vpi_error_info;

/* vpi_chk_error states */
#define vpiCompile 1
#define vpiPLI 2
#define vpiRun 3

vpiHandle vpi_register_systf(p_vpi_systf_data systf_data_p);
void vpi_get_systf_info(vpiHandle object, p_vpi_systf_data systf_data_p);
PLI_INT32 vpi_put_userdata(vpiHandle obj, void *userdata);
void *vpi_get_userdata(vpiHandle obj);
vpiHandle vpi_register_cb(p_cb_data cb_data_p);
PLI_INT32 vpi_remove_cb(vpiHandle cb_obj);
void vpi_get_cb_info(vpiHandle object, p_cb_data cb_data_p);
vpiHandle vpi_handle_by_name(PLI_BYTE8 *name, vpiHandle scope);
vpiHandle vpi_handle_by_index(vpiHandle object, PLI_INT32 indx);
vpiHandle vpi_handle(PLI_INT32 type, vpiHandle refHandle);
vpiHandle vpi_iterate(PLI_INT32 type, vpiHandle refHandle);
vpiHandle vpi_scan(vpiHandle iterator);
PLI_INT32 vpi_get(PLI_INT32 property, vpiHandle object);
PLI_INT64 vpi_get64(PLI_INT32 property, vpiHandle object);
PLI_BYTE8 *vpi_get_str(PLI_INT32 property, vpiHandle object);
void vpi_get_value(vpiHandle expr, p_vpi_value value_p);
vpiHandle vpi_put_value(vpiHandle object, p_vpi_value value_p, p_vpi_time time_p, PLI_INT32 flags);
void vpi_get_time(vpiHandle object, p_vpi_time time_p);
PLI_INT32 vpi_get_vlog_info(p_vpi_vlog_info vlog_info_p);
PLI_INT32 vpi_chk_error(p_vpi_error_info error_info_p);
PLI_INT32 vpi_compare_objects(vpiHandle object1, vpiHandle object2);
PLI_INT32 vpi_release_handle(vpiHandle object);
PLI_INT32 vpi_free_object(vpiHandle object);
PLI_INT32 vpi_printf(PLI_BYTE8 *format, ...);
PLI_INT32 vpi_vprintf(PLI_BYTE8 *format, va_list ap);
PLI_INT32 vpi_mcd_printf(PLI_UINT32 mcd, PLI_BYTE8 *format, ...);
PLI_INT32 vpi_mcd_vprintf(PLI_UINT32 mcd, PLI_BYTE8 *format, va_list ap);
PLI_INT32 vpi_flush(void);
PLI_INT32 vpi_mcd_flush(PLI_UINT32 mcd);
PLI_INT32 vpi_control(PLI_INT32 operation, ...);

#ifdef __cplusplus
}
#endif

#endif
