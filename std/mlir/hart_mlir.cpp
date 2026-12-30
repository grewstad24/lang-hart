#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

#include "mlir/Conversion/ArithToLLVM/ArithToLLVM.h"
#include "mlir/Conversion/ControlFlowToLLVM/ControlFlowToLLVM.h"
#include "mlir/Conversion/FuncToLLVM/ConvertFuncToLLVM.h"
#include "mlir/Conversion/FuncToLLVM/ConvertFuncToLLVMPass.h"
#include "mlir/Conversion/ReconcileUnrealizedCasts/ReconcileUnrealizedCasts.h"
#include "mlir/Conversion/SCFToControlFlow/SCFToControlFlow.h"
#include "mlir/Dialect/Arith/IR/Arith.h"
#include "mlir/Dialect/ControlFlow/IR/ControlFlowOps.h"
#include "mlir/Dialect/Func/IR/FuncOps.h"
#include "mlir/Dialect/LLVMIR/LLVMDialect.h"
#include "mlir/Dialect/SCF/IR/SCF.h"
#include "mlir/IR/Builders.h"
#include "mlir/IR/BuiltinAttributes.h"
#include "mlir/IR/BuiltinOps.h"
#include "mlir/IR/BuiltinTypes.h"
#include "mlir/IR/IRMapping.h"
#include "mlir/IR/MLIRContext.h"
#include "llvm/ADT/DenseMap.h"
#include "mlir/IR/Verifier.h"
#include "mlir/Conversion/LLVMCommon/ConversionTarget.h"
#include "mlir/Conversion/LLVMCommon/TypeConverter.h"
#include "mlir/Pass/Pass.h"
#include "mlir/Pass/PassManager.h"
#include "mlir/Transforms/DialectConversion.h"
#include "mlir/Target/LLVMIR/Dialect/Builtin/BuiltinToLLVMIRTranslation.h"
#include "mlir/Target/LLVMIR/Dialect/LLVMIR/LLVMToLLVMIRTranslation.h"
#include "mlir/Target/LLVMIR/Export.h"
#include "mlir/Target/LLVMIR/TypeToLLVM.h"

#include "llvm/IR/Attributes.h"
#include "llvm/IR/DataLayout.h"
#include "llvm/TargetParser/Host.h"
#include "llvm/TargetParser/SubtargetFeature.h"
#include "llvm/IR/LLVMContext.h"
#include "llvm/IR/LegacyPassManager.h"
#include "llvm/IR/Module.h"
#include "llvm/IR/Verifier.h"
#include "llvm/MC/TargetRegistry.h"
#include "llvm/Passes/PassBuilder.h"
#include "llvm/Support/CodeGen.h"
#include "llvm/Support/FileSystem.h"
#include "llvm/Support/TargetSelect.h"
#include "llvm/Support/raw_ostream.h"
#include "llvm/Target/TargetMachine.h"
#include "llvm/Target/TargetOptions.h"

using namespace mlir;

namespace {

struct HartMlirContext {
  MLIRContext mlirCtx;
  OpBuilder builder;
  llvm::LLVMContext llvmCtx;
  llvm::TargetMachine *tm = nullptr;
  llvm::DataLayout dataLayout;
  std::unique_ptr<LLVM::TypeToLLVMIRTranslator> typeTranslator;
  unsigned strCounter = 0;
  unsigned globalCounter = 0;

  HartMlirContext()
      : builder(&mlirCtx),
        dataLayout("") {
    mlirCtx.disableMultithreading();
    mlirCtx.printOpOnDiagnostic(false);
    mlirCtx.getOrLoadDialect<func::FuncDialect>();
    mlirCtx.getOrLoadDialect<arith::ArithDialect>();
    mlirCtx.getOrLoadDialect<scf::SCFDialect>();
    mlirCtx.getOrLoadDialect<cf::ControlFlowDialect>();
    mlirCtx.getOrLoadDialect<LLVM::LLVMDialect>();
    registerBuiltinDialectTranslation(mlirCtx);
    registerLLVMDialectTranslation(mlirCtx);
  }

  ~HartMlirContext() {
    typeTranslator.reset();
    delete tm;
  }

  void ensureTypeTranslator() {
    if (!typeTranslator) {
      typeTranslator = std::make_unique<LLVM::TypeToLLVMIRTranslator>(llvmCtx);
    }
  }

  llvm::Type *toLLVMType(Type ty) {
    ensureTypeTranslator();
    return typeTranslator->translateType(ty);
  }

  Location loc() { return builder.getUnknownLoc(); }
};

static inline Type unwrapType(void *p) {
  return p ? Type::getFromOpaquePointer(p) : Type();
}

static inline void *wrapType(Type t) {
  return t ? const_cast<void *>(t.getAsOpaquePointer()) : nullptr;
}

static inline Value unwrapValue(void *p) {
  return p ? Value::getFromOpaquePointer(p) : Value();
}

static inline void *wrapValue(Value v) {
  return v ? v.getAsOpaquePointer() : nullptr;
}

static inline Block *unwrapBlock(void *p) {
  return static_cast<Block *>(p);
}

static inline Operation *unwrapOp(void *p) {
  return static_cast<Operation *>(p);
}

static inline ModuleOp unwrapMod(void *p) {
  return p ? cast<ModuleOp>(static_cast<Operation *>(p)) : ModuleOp();
}

static arith::CmpFPredicate mapFCmpPred(int32_t pred) {
  // OEQ=1, OGT=2, OGE=3, OLT=4, OLE=5, ONE=6
  switch (pred) {
  case 1: return arith::CmpFPredicate::OEQ;
  case 2: return arith::CmpFPredicate::OGT;
  case 3: return arith::CmpFPredicate::OGE;
  case 4: return arith::CmpFPredicate::OLT;
  case 5: return arith::CmpFPredicate::OLE;
  case 6: return arith::CmpFPredicate::ONE;
  default: return arith::CmpFPredicate::OEQ;
  }
}

static arith::CmpIPredicate mapICmpPred(int32_t pred) {
  // Match LLVMIntPredicate values used by Hart codegen:
  // EQ=32, NE=33, UGT=34, UGE=35, ULT=36, ULE=37, SGT=38, SGE=39, SLT=40, SLE=41
  switch (pred) {
  case 32: return arith::CmpIPredicate::eq;
  case 33: return arith::CmpIPredicate::ne;
  case 34: return arith::CmpIPredicate::ugt;
  case 35: return arith::CmpIPredicate::uge;
  case 36: return arith::CmpIPredicate::ult;
  case 37: return arith::CmpIPredicate::ule;
  case 38: return arith::CmpIPredicate::sgt;
  case 39: return arith::CmpIPredicate::sge;
  case 40: return arith::CmpIPredicate::slt;
  case 41: return arith::CmpIPredicate::sle;
  default: return arith::CmpIPredicate::eq;
  }
}

static LLVM::ICmpPredicate mapLLVMICmpPred(int32_t pred) {
  switch (pred) {
  case 32: return LLVM::ICmpPredicate::eq;
  case 33: return LLVM::ICmpPredicate::ne;
  case 34: return LLVM::ICmpPredicate::ugt;
  case 35: return LLVM::ICmpPredicate::uge;
  case 36: return LLVM::ICmpPredicate::ult;
  case 37: return LLVM::ICmpPredicate::ule;
  case 38: return LLVM::ICmpPredicate::sgt;
  case 39: return LLVM::ICmpPredicate::sge;
  case 40: return LLVM::ICmpPredicate::slt;
  case 41: return LLVM::ICmpPredicate::sle;
  default: return LLVM::ICmpPredicate::eq;
  }
}

static char *dupCStr(const std::string &s) {
  char *buf = static_cast<char *>(std::malloc(s.size() + 1));
  if (buf) {
    std::memcpy(buf, s.data(), s.size());
    buf[s.size()] = '\0';
  }
  return buf;
}

static Type convertFuncTypeToLLVM(HartMlirContext *ctx, FunctionType fty) {
  std::vector<Type> params(fty.getInputs().begin(), fty.getInputs().end());
  Type ret = fty.getNumResults() == 0
                 ? static_cast<Type>(LLVM::LLVMVoidType::get(&ctx->mlirCtx))
                 : fty.getResult(0);
  return LLVM::LLVMFunctionType::get(ret, params, false);
}

static std::string makeZeroInitStr(size_t n) {
  return std::string(n, '\0');
}

} // namespace

extern "C" {

// ---- Target initialization & context ----

void HartMlirInitTargets() {
  LLVMInitializeX86TargetInfo();
  LLVMInitializeX86Target();
  LLVMInitializeX86TargetMC();
  LLVMInitializeX86AsmPrinter();
#ifdef HART_ENABLE_AARCH64
  LLVMInitializeAArch64TargetInfo();
  LLVMInitializeAArch64Target();
  LLVMInitializeAArch64TargetMC();
  LLVMInitializeAArch64AsmPrinter();
#endif
}

void *HartMlirContextCreate() { return new HartMlirContext(); }

void HartMlirContextDispose(void *ctx_p) {
  delete static_cast<HartMlirContext *>(ctx_p);
}

int32_t HartMlirSetTarget(void *ctx_p, const char *triple_c, int32_t opt_level,
                          char **err_out) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  std::string tripleStr = triple_c ? triple_c : "";
  std::string err;
  const llvm::Target *target = llvm::TargetRegistry::lookupTarget(tripleStr, err);
  if (!target) {
    if (err_out)
      *err_out = dupCStr(err);
    return 1;
  }
  llvm::CodeGenOptLevel cgOpt = llvm::CodeGenOptLevel::None;
  if (opt_level == 1)
    cgOpt = llvm::CodeGenOptLevel::Less;
  else if (opt_level == 2)
    cgOpt = llvm::CodeGenOptLevel::Default;
  else if (opt_level >= 3)
    cgOpt = llvm::CodeGenOptLevel::Aggressive;

  llvm::TargetOptions opt;
  opt.MCOptions.AsmVerbose = false;
  if (opt_level == 0) {
    opt.EnableFastISel = true;
    opt.NoTrapAfterNoreturn = true;
  }
  std::string cpu = "generic";
  std::string features;
  if (opt_level >= 3) {
    cpu = llvm::sys::getHostCPUName().str();
    if (cpu.empty())
      cpu = "generic";
    llvm::StringMap<bool> featMap = llvm::sys::getHostCPUFeatures();
    llvm::SubtargetFeatures subFeats;
    for (auto &kv : featMap)
      subFeats.AddFeature(kv.first(), kv.second);
    features = subFeats.getString();
  }
  delete ctx->tm;
  ctx->tm = target->createTargetMachine(llvm::Triple(tripleStr), cpu, features,
                                        opt, llvm::Reloc::Static,
                                        llvm::CodeModel::Small, cgOpt);
  if (!ctx->tm) {
    if (err_out)
      *err_out = dupCStr("failed to create TargetMachine");
    return 1;
  }
  if (opt_level == 0) {
    ctx->tm->setFastISel(true);
  }
  ctx->dataLayout = ctx->tm->createDataLayout();
  return 0;
}

void HartMlirDisposeMessage(char *msg) { std::free(msg); }

// ---- Module ----

void *HartMlirModuleCreate(void *ctx_p, const char *name_c) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = ModuleOp::create(ctx->loc(), StringRef(name_c ? name_c : "hart_mod"));
  if (ctx->tm) {
    mod->setAttr("llvm.data_layout",
                 ctx->builder.getStringAttr(ctx->dataLayout.getStringRepresentation()));
    mod->setAttr("llvm.target_triple",
                 ctx->builder.getStringAttr(ctx->tm->getTargetTriple().str()));
  }
  return mod.getOperation();
}

void HartMlirModuleDispose(void *mod_p) {
  if (mod_p)
    unwrapOp(mod_p)->erase();
}

void *HartMlirModuleGetBody(void *mod_p) {
  return unwrapMod(mod_p).getBody();
}

int32_t HartMlirModuleVerify(void *mod_p, char **err_out) {
  std::string errStr;
  llvm::raw_string_ostream os(errStr);
  ModuleOp mod = unwrapMod(mod_p);
  if (failed(verify(mod))) {
    if (err_out)
      *err_out = dupCStr(errStr.empty() ? "MLIR module verification failed" : errStr);
    return 1;
  }
  return 0;
}

void HartMlirModuleDump(void *mod_p) { unwrapMod(mod_p).print(llvm::errs()); }

// ---- Types ----

void *HartMlirIntType(void *ctx_p, uint32_t bits) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapType(ctx->builder.getIntegerType(bits));
}

void *HartMlirVoidType(void *ctx_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapType(LLVM::LLVMVoidType::get(&ctx->mlirCtx));
}

void *HartMlirPtrType(void *ctx_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapType(LLVM::LLVMPointerType::get(&ctx->mlirCtx));
}

void *HartMlirArrayType(void *ctx_p, void *elem_ty_p, uint64_t count) {
  (void)ctx_p;
  return wrapType(LLVM::LLVMArrayType::get(unwrapType(elem_ty_p), count));
}

void *HartMlirStructType(void *ctx_p, void **elems_p, uint32_t count,
                         int32_t packed) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<Type> elems;
  elems.reserve(count);
  for (uint32_t i = 0; i < count; ++i)
    elems.push_back(unwrapType(elems_p[i]));
  return wrapType(LLVM::LLVMStructType::getLiteral(&ctx->mlirCtx, elems, packed != 0));
}

void *HartMlirFuncType(void *ctx_p, void **params_p, uint32_t nparams,
                       void *ret_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<Type> params;
  params.reserve(nparams);
  for (uint32_t i = 0; i < nparams; ++i)
    params.push_back(unwrapType(params_p[i]));
  SmallVector<Type> rets;
  if (ret_ty_p) {
    Type rt = unwrapType(ret_ty_p);
    if (!isa<LLVM::LLVMVoidType>(rt))
      rets.push_back(rt);
  }
  return wrapType(ctx->builder.getFunctionType(params, rets));
}

void *HartMlirLLVMFuncType(void *ctx_p, void **params_p, uint32_t nparams,
                           void *ret_ty_p, int32_t is_vararg) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<Type> params;
  params.reserve(nparams);
  for (uint32_t i = 0; i < nparams; ++i)
    params.push_back(unwrapType(params_p[i]));
  Type ret = ret_ty_p ? unwrapType(ret_ty_p)
                      : static_cast<Type>(LLVM::LLVMVoidType::get(&ctx->mlirCtx));
  return wrapType(LLVM::LLVMFunctionType::get(ret, params, is_vararg != 0));
}

void *HartMlirTypeOf(void *val_p) {
  Value v = unwrapValue(val_p);
  return v ? wrapType(v.getType()) : nullptr;
}

int32_t HartMlirIsPtrType(void *ty_p) {
  return ty_p && isa<LLVM::LLVMPointerType>(unwrapType(ty_p)) ? 1 : 0;
}

int32_t HartMlirIsIntType(void *ty_p) {
  return ty_p && isa<IntegerType>(unwrapType(ty_p)) ? 1 : 0;
}

uint32_t HartMlirGetIntWidth(void *ty_p) {
  if (ty_p) {
    if (auto it = dyn_cast<IntegerType>(unwrapType(ty_p)))
      return it.getWidth();
  }
  return 0;
}

void *HartMlirFloatType(void *ctx_p, uint32_t bits) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (bits == 32)
    return wrapType(ctx->builder.getF32Type());
  return wrapType(ctx->builder.getF64Type());
}

int32_t HartMlirIsFloatType(void *ty_p) {
  return ty_p && isa<FloatType>(unwrapType(ty_p)) ? 1 : 0;
}

uint32_t HartMlirGetFloatWidth(void *ty_p) {
  if (ty_p) {
    if (auto ft = dyn_cast<FloatType>(unwrapType(ty_p)))
      return ft.getWidth();
  }
  return 0;
}

int32_t HartMlirTypesEqual(void *a_p, void *b_p) {
  return unwrapType(a_p) == unwrapType(b_p) ? 1 : 0;
}

uint64_t HartMlirABISizeOfType(void *ctx_p, void *ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (!ty_p)
    return 0;
  llvm::Type *lt = ctx->toLLVMType(unwrapType(ty_p));
  if (!lt || !lt->isSized())
    return 0;
  return ctx->dataLayout.getTypeAllocSize(lt).getFixedValue();
}

uint32_t HartMlirABIAlignmentOfType(void *ctx_p, void *ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (!ty_p)
    return 1;
  llvm::Type *lt = ctx->toLLVMType(unwrapType(ty_p));
  if (!lt || !lt->isSized())
    return 1;
  return static_cast<uint32_t>(ctx->dataLayout.getABITypeAlign(lt).value());
}

uint64_t HartMlirOffsetOfElement(void *ctx_p, void *struct_ty_p, uint32_t idx) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (!struct_ty_p)
    return 0;
  llvm::Type *lt = ctx->toLLVMType(unwrapType(struct_ty_p));
  auto *st = llvm::dyn_cast_or_null<llvm::StructType>(lt);
  if (!st || idx >= st->getNumElements())
    return 0;
  return ctx->dataLayout.getStructLayout(st)->getElementOffset(idx);
}

// ---- Insertion points & blocks ----

void *HartMlirBlockCreate() { return new Block(); }

void *HartMlirBlockAppend(void *fn_op_p) {
  Operation *op = unwrapOp(fn_op_p);
  if (!op)
    return nullptr;
  Block *bb = new Block();
  op->getRegion(0).push_back(bb);
  return bb;
}

void *HartMlirBlockGetEntry(void *fn_op_p) {
  Operation *op = unwrapOp(fn_op_p);
  if (!op || op->getRegion(0).empty())
    return nullptr;
  return &op->getRegion(0).front();
}

void *HartMlirBlockGetArg(void *bb_p, uint32_t idx) {
  Block *bb = unwrapBlock(bb_p);
  if (!bb || idx >= bb->getNumArguments())
    return nullptr;
  return wrapValue(bb->getArgument(idx));
}

void HartMlirSetInsertEnd(void *ctx_p, void *bb_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.setInsertionPointToEnd(unwrapBlock(bb_p));
}

void HartMlirSetInsertStart(void *ctx_p, void *bb_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.setInsertionPointToStart(unwrapBlock(bb_p));
}

void *HartMlirGetInsertBlock(void *ctx_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return ctx->builder.getInsertionBlock();
}

int32_t HartMlirBlockIsTerminated(void *bb_p) {
  Block *bb = unwrapBlock(bb_p);
  if (!bb || bb->empty())
    return 0;
  return bb->back().hasTrait<OpTrait::IsTerminator>() ? 1 : 0;
}

// ---- func dialect ----

void *HartMlirFuncAdd(void *ctx_p, void *mod_p, const char *name_c,
                      void *fn_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  FunctionType fty = cast<FunctionType>(unwrapType(fn_ty_p));
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToEnd(mod.getBody());
  auto fn = ctx->builder.create<func::FuncOp>(ctx->loc(), name_c, fty);
  return fn.getOperation();
}

void *HartMlirFuncAddEntryBlock(void *fn_op_p) {
  auto fn = cast<func::FuncOp>(unwrapOp(fn_op_p));
  return fn.addEntryBlock();
}

void *HartMlirFuncLookup(void *mod_p, const char *name_c) {
  ModuleOp mod = unwrapMod(mod_p);
  if (auto fn = mod.lookupSymbol<func::FuncOp>(name_c))
    return fn.getOperation();
  return nullptr;
}

void *HartMlirFuncCall(void *ctx_p, const char *callee_c, void **args_p,
                       uint32_t nargs, void *ret_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<Value> args;
  args.reserve(nargs);
  for (uint32_t i = 0; i < nargs; ++i)
    args.push_back(unwrapValue(args_p[i]));
  SmallVector<Type> rets;
  if (ret_ty_p) {
    Type rt = unwrapType(ret_ty_p);
    if (!isa<LLVM::LLVMVoidType>(rt))
      rets.push_back(rt);
  }
  auto call = ctx->builder.create<func::CallOp>(
      ctx->loc(), callee_c, rets, args);
  return call.getNumResults() > 0 ? wrapValue(call.getResult(0)) : nullptr;
}

void HartMlirFuncReturn(void *ctx_p, void *val_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (val_p) {
    SmallVector<Value, 1> vals;
    vals.push_back(unwrapValue(val_p));
    ctx->builder.create<func::ReturnOp>(ctx->loc(), vals);
  } else {
    ctx->builder.create<func::ReturnOp>(ctx->loc());
  }
}

// ---- arith dialect ----

void *HartMlirArithConstInt(void *ctx_p, void *ty_p, uint64_t val,
                            int32_t is_signed) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Type ty = unwrapType(ty_p);
  auto it = cast<IntegerType>(ty);
  APInt ap(it.getWidth(), val, is_signed != 0);
  auto attr = ctx->builder.getIntegerAttr(ty, ap);
  return wrapValue(ctx->builder.create<arith::ConstantIntOp>(ctx->loc(), ty, ap.getSExtValue()));
}

void *HartMlirArithAddI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::AddIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithSubI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::SubIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithMulI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::MulIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithDivSI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::DivSIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithDivUI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::DivUIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithRemSI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::RemSIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithRemUI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::RemUIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithAndI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::AndIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithOrI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::OrIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithShLI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::ShLIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithShRSI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::ShRSIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithShRUI(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::ShRUIOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithCmpI(void *ctx_p, int32_t pred, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::CmpIOp>(
      ctx->loc(), mapICmpPred(pred), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithExtSI(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::ExtSIOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithExtUI(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::ExtUIOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithTruncI(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::TruncIOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithConstFloat(void *ctx_p, void *ty_p, const char *str_c) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  FloatType fty = cast<FloatType>(unwrapType(ty_p));
  double dv = str_c ? std::strtod(str_c, nullptr) : 0.0;
  APFloat apf(dv);
  bool losesInfo = false;
  apf.convert(fty.getFloatSemantics(), APFloat::rmNearestTiesToEven, &losesInfo);
  return wrapValue(ctx->builder.create<arith::ConstantFloatOp>(
      ctx->loc(), fty, apf));
}

void *HartMlirArithAddF(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::AddFOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithSubF(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::SubFOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithMulF(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::MulFOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithDivF(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::DivFOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithRemF(void *ctx_p, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::RemFOp>(ctx->loc(), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithCmpF(void *ctx_p, int32_t pred, void *lhs_p, void *rhs_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::CmpFOp>(
      ctx->loc(), mapFCmpPred(pred), unwrapValue(lhs_p), unwrapValue(rhs_p)));
}

void *HartMlirArithExtF(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::ExtFOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithTruncF(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::TruncFOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithSIToFP(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::SIToFPOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithUIToFP(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::UIToFPOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithFPToSI(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::FPToSIOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void *HartMlirArithFPToUI(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<arith::FPToUIOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

// ---- scf dialect ----

void *HartMlirScfIfCreate(void *ctx_p, void *cond_p, void *res_ty_p,
                          int32_t with_else, void **then_bb_out,
                          void **else_bb_out) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<Type, 1> rets;
  if (res_ty_p)
    rets.push_back(unwrapType(res_ty_p));
  auto ifOp = ctx->builder.create<scf::IfOp>(ctx->loc(), rets, unwrapValue(cond_p),
                                             with_else != 0);
  if (then_bb_out)
    *then_bb_out = ifOp.thenBlock();
  if (else_bb_out)
    *else_bb_out = with_else != 0 ? ifOp.elseBlock() : nullptr;
  return ifOp.getOperation();
}

void *HartMlirScfIfResult(void *if_op_p) {
  auto ifOp = cast<scf::IfOp>(unwrapOp(if_op_p));
  return ifOp.getNumResults() > 0 ? wrapValue(ifOp.getResult(0)) : nullptr;
}

void HartMlirScfYield(void *ctx_p, void *val_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (val_p) {
    SmallVector<Value, 1> vals;
    vals.push_back(unwrapValue(val_p));
    ctx->builder.create<scf::YieldOp>(ctx->loc(), vals);
  } else {
    ctx->builder.create<scf::YieldOp>(ctx->loc());
  }
}

void *HartMlirScfWhileCreate(void *ctx_p, void **before_bb_out,
                             void **after_bb_out) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  auto whileOp = ctx->builder.create<scf::WhileOp>(ctx->loc(), TypeRange{}, ValueRange{});
  Block *before = ctx->builder.createBlock(&whileOp.getBefore());
  Block *after = ctx->builder.createBlock(&whileOp.getAfter());
  if (before_bb_out)
    *before_bb_out = before;
  if (after_bb_out)
    *after_bb_out = after;
  return whileOp.getOperation();
}

void HartMlirScfCondition(void *ctx_p, void *cond_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.create<scf::ConditionOp>(ctx->loc(), unwrapValue(cond_p), ValueRange{});
}

// ---- llvm dialect ----

void *HartMlirLlvmNull(void *ctx_p, void *ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Type ty = unwrapType(ty_p);
  if (isa<LLVM::LLVMPointerType>(ty))
    return wrapValue(ctx->builder.create<LLVM::ZeroOp>(ctx->loc(), ty));
  return wrapValue(ctx->builder.create<LLVM::ZeroOp>(ctx->loc(), ty));
}

void *HartMlirLlvmUndef(void *ctx_p, void *ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<LLVM::UndefOp>(ctx->loc(), unwrapType(ty_p)));
}

void *HartMlirLlvmAllocaInEntry(void *ctx_p, void *fn_op_p, void *elem_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Operation *fn = unwrapOp(fn_op_p);
  Block &entry = fn->getRegion(0).front();
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToStart(&entry);
  Type i64Ty = ctx->builder.getIntegerType(64);
  Value one = ctx->builder.create<arith::ConstantIntOp>(ctx->loc(), i64Ty, 1);
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  return wrapValue(ctx->builder.create<LLVM::AllocaOp>(
      ctx->loc(), ptrTy, unwrapType(elem_ty_p), one, 0));
}

void *HartMlirLlvmAlloca(void *ctx_p, void *elem_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Type i64Ty = ctx->builder.getIntegerType(64);
  Value one = ctx->builder.create<arith::ConstantIntOp>(ctx->loc(), i64Ty, 1);
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  return wrapValue(ctx->builder.create<LLVM::AllocaOp>(
      ctx->loc(), ptrTy, unwrapType(elem_ty_p), one, 0));
}

void *HartMlirLlvmLoad(void *ctx_p, void *elem_ty_p, void *ptr_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<LLVM::LoadOp>(
      ctx->loc(), unwrapType(elem_ty_p), unwrapValue(ptr_p)));
}

void HartMlirLlvmStore(void *ctx_p, void *val_p, void *ptr_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.create<LLVM::StoreOp>(ctx->loc(), unwrapValue(val_p), unwrapValue(ptr_p));
}

void *HartMlirLlvmGEP(void *ctx_p, void *elem_ty_p, void *base_p,
                      void **indices_p, uint32_t nindices) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<LLVM::GEPArg> args;
  args.reserve(nindices);
  for (uint32_t i = 0; i < nindices; ++i)
    args.push_back(unwrapValue(indices_p[i]));
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  return wrapValue(ctx->builder.create<LLVM::GEPOp>(
      ctx->loc(), ptrTy, unwrapType(elem_ty_p), unwrapValue(base_p), args));
}

void *HartMlirLlvmStructGEP(void *ctx_p, void *struct_ty_p, void *base_p,
                            uint32_t field_idx) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  SmallVector<LLVM::GEPArg> args;
  args.push_back(int32_t(0));
  args.push_back(static_cast<int32_t>(field_idx));
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  return wrapValue(ctx->builder.create<LLVM::GEPOp>(
      ctx->loc(), ptrTy, unwrapType(struct_ty_p), unwrapValue(base_p), args));
}

void *HartMlirLlvmExtractValue(void *ctx_p, void *agg_p, uint32_t idx) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Value agg = unwrapValue(agg_p);
  return wrapValue(ctx->builder.create<LLVM::ExtractValueOp>(
      ctx->loc(), agg, ArrayRef<int64_t>{idx}));
}

void *HartMlirLlvmInsertValue(void *ctx_p, void *agg_p, void *val_p,
                              uint32_t idx) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<LLVM::InsertValueOp>(
      ctx->loc(), unwrapValue(agg_p), unwrapValue(val_p), ArrayRef<int64_t>{idx}));
}

void *HartMlirLlvmIntToPtr(void *ctx_p, void *val_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  return wrapValue(ctx->builder.create<LLVM::IntToPtrOp>(
      ctx->loc(), ptrTy, unwrapValue(val_p)));
}

void *HartMlirLlvmPtrToInt(void *ctx_p, void *val_p, void *dst_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return wrapValue(ctx->builder.create<LLVM::PtrToIntOp>(
      ctx->loc(), unwrapType(dst_ty_p), unwrapValue(val_p)));
}

void HartMlirLlvmBr(void *ctx_p, void *dest_bb_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.create<LLVM::BrOp>(ctx->loc(), ValueRange{}, unwrapBlock(dest_bb_p));
}

void HartMlirLlvmCondBr(void *ctx_p, void *cond_p, void *then_bb_p,
                        void *else_bb_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.create<LLVM::CondBrOp>(ctx->loc(), unwrapValue(cond_p),
                                      unwrapBlock(then_bb_p),
                                      unwrapBlock(else_bb_p));
}

void HartMlirLlvmUnreachable(void *ctx_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ctx->builder.create<LLVM::UnreachableOp>(ctx->loc());
}

void *HartMlirLlvmFuncAdd(void *ctx_p, void *mod_p, const char *name_c,
                          void *llvm_fn_ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  if (auto existing = mod.lookupSymbol<LLVM::LLVMFuncOp>(name_c))
    return existing.getOperation();
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToEnd(mod.getBody());
  auto fty = cast<LLVM::LLVMFunctionType>(unwrapType(llvm_fn_ty_p));
  auto fn = ctx->builder.create<LLVM::LLVMFuncOp>(ctx->loc(), name_c, fty);
  return fn.getOperation();
}

void *HartMlirLlvmFuncLookup(void *mod_p, const char *name_c) {
  ModuleOp mod = unwrapMod(mod_p);
  if (auto fn = mod.lookupSymbol<LLVM::LLVMFuncOp>(name_c))
    return fn.getOperation();
  return nullptr;
}

void *HartMlirLlvmCall(void *ctx_p, const char *callee_c, void *llvm_fn_ty_p,
                       void **args_p, uint32_t nargs) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  auto fty = cast<LLVM::LLVMFunctionType>(unwrapType(llvm_fn_ty_p));
  SmallVector<Value> args;
  args.reserve(nargs);
  for (uint32_t i = 0; i < nargs; ++i)
    args.push_back(unwrapValue(args_p[i]));
  auto sym = FlatSymbolRefAttr::get(&ctx->mlirCtx, callee_c);
  auto call = ctx->builder.create<LLVM::CallOp>(ctx->loc(), fty, sym, args);
  return call.getNumResults() > 0 ? wrapValue(call.getResult()) : nullptr;
}

void *HartMlirLlvmCallIndirect(void *ctx_p, void *callee_ptr_p,
                               void *llvm_fn_ty_p, void **args_p,
                               uint32_t nargs) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  auto fty = cast<LLVM::LLVMFunctionType>(unwrapType(llvm_fn_ty_p));
  SmallVector<Value> args;
  args.reserve(1 + nargs);
  args.push_back(unwrapValue(callee_ptr_p));
  for (uint32_t i = 0; i < nargs; ++i)
    args.push_back(unwrapValue(args_p[i]));
  auto call = ctx->builder.create<LLVM::CallOp>(ctx->loc(), fty, ValueRange(args));
  return call.getNumResults() > 0 ? wrapValue(call.getResult()) : nullptr;
}

void *HartMlirCallOp(void *ctx_p, void *callee_op_p, void *llvm_fn_ty_p,
                     void **args_p, uint32_t nargs) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Operation *op = unwrapOp(callee_op_p);
  SmallVector<Value> args;
  args.reserve(nargs);
  for (uint32_t i = 0; i < nargs; ++i)
    args.push_back(unwrapValue(args_p[i]));

  if (auto fn = dyn_cast<func::FuncOp>(op)) {
    FunctionType fty = fn.getFunctionType();
    auto call = ctx->builder.create<func::CallOp>(
        ctx->loc(), fn.getSymName(), fty.getResults(), args);
    return call.getNumResults() > 0 ? wrapValue(call.getResult(0)) : nullptr;
  }
  if (auto lfn = dyn_cast<LLVM::LLVMFuncOp>(op)) {
    auto fty = llvm_fn_ty_p
                   ? cast<LLVM::LLVMFunctionType>(unwrapType(llvm_fn_ty_p))
                   : lfn.getFunctionType();
    auto sym = FlatSymbolRefAttr::get(&ctx->mlirCtx, lfn.getSymName());
    auto call = ctx->builder.create<LLVM::CallOp>(ctx->loc(), fty, sym, args);
    return call.getNumResults() > 0 ? wrapValue(call.getResult()) : nullptr;
  }
  // Otherwise treat callee_op_p as a function-pointer Value
  auto fty = cast<LLVM::LLVMFunctionType>(unwrapType(llvm_fn_ty_p));
  SmallVector<Value> allArgs;
  allArgs.reserve(1 + nargs);
  allArgs.push_back(unwrapValue(callee_op_p));
  for (Value a : args)
    allArgs.push_back(a);
  auto call = ctx->builder.create<LLVM::CallOp>(ctx->loc(), fty, ValueRange(allArgs));
  return call.getNumResults() > 0 ? wrapValue(call.getResult()) : nullptr;
}

void *HartMlirFuncOrLlvmLookup(void *mod_p, const char *name_c) {
  ModuleOp mod = unwrapMod(mod_p);
  if (auto fn = mod.lookupSymbol<func::FuncOp>(name_c))
    return fn.getOperation();
  if (auto lfn = mod.lookupSymbol<LLVM::LLVMFuncOp>(name_c))
    return lfn.getOperation();
  return nullptr;
}

void *HartMlirAddExternalOrFunc(void *ctx_p, void *mod_p, const char *name_c,
                                void *llvm_fn_ty_p, int32_t is_hart_func) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  if (auto fn = mod.lookupSymbol<func::FuncOp>(name_c))
    return fn.getOperation();
  if (auto lfn = mod.lookupSymbol<LLVM::LLVMFuncOp>(name_c))
    return lfn.getOperation();

  auto lfty = cast<LLVM::LLVMFunctionType>(unwrapType(llvm_fn_ty_p));
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToEnd(mod.getBody());

  if (is_hart_func && !lfty.isVarArg()) {
    SmallVector<Type> rets;
    if (!isa<LLVM::LLVMVoidType>(lfty.getReturnType()))
      rets.push_back(lfty.getReturnType());
    FunctionType fty = ctx->builder.getFunctionType(lfty.getParams(), rets);
    auto fn = ctx->builder.create<func::FuncOp>(ctx->loc(), name_c, fty);
    fn.setPrivate();
    return fn.getOperation();
  }
  auto lfn = ctx->builder.create<LLVM::LLVMFuncOp>(ctx->loc(), name_c, lfty);
  return lfn.getOperation();
}

void *HartMlirFuncAddEntryAny(void *fn_op_p) {
  Operation *op = unwrapOp(fn_op_p);
  if (auto fn = dyn_cast<func::FuncOp>(op))
    return fn.addEntryBlock();
  if (auto lfn = dyn_cast<LLVM::LLVMFuncOp>(op)) {
    OpBuilder b(lfn.getContext());
    return lfn.addEntryBlock(b);
  }
  return nullptr;
}

void HartMlirReturnAny(void *ctx_p, void *val_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Block *bb = ctx->builder.getInsertionBlock();
  Operation *parent = bb ? bb->getParentOp() : nullptr;
  SmallVector<Value, 1> vals;
  if (val_p)
    vals.push_back(unwrapValue(val_p));
  if (parent && isa<func::FuncOp>(parent))
    ctx->builder.create<func::ReturnOp>(ctx->loc(), vals);
  else
    ctx->builder.create<LLVM::ReturnOp>(ctx->loc(), vals);
}

void HartMlirLlvmReturn(void *ctx_p, void *val_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (val_p) {
    SmallVector<Value, 1> vals;
    vals.push_back(unwrapValue(val_p));
    ctx->builder.create<LLVM::ReturnOp>(ctx->loc(), vals);
  } else {
    ctx->builder.create<LLVM::ReturnOp>(ctx->loc(), ValueRange{});
  }
}

void *HartMlirLlvmGlobalAdd(void *ctx_p, void *mod_p, const char *name_c,
                            void *ty_p, int32_t is_const, int32_t is_internal) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  if (auto existing = mod.lookupSymbol<LLVM::GlobalOp>(name_c))
    return existing.getOperation();
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToEnd(mod.getBody());
  Type ty = unwrapType(ty_p);
  auto linkage = is_internal ? LLVM::Linkage::Internal : LLVM::Linkage::External;
  Attribute zeroAttr = ctx->builder.getZeroAttr(ty);
  auto gop = ctx->builder.create<LLVM::GlobalOp>(
      ctx->loc(), ty, is_const != 0, linkage, name_c, zeroAttr);
  if (!zeroAttr && !is_const) {
    // External non-const globals need a definition (zeroinitializer) for structs/arrays
    OpBuilder::InsertionGuard initGuard(ctx->builder);
    Region &r = gop.getInitializerRegion();
    Block *bb = ctx->builder.createBlock(&r);
    ctx->builder.setInsertionPointToEnd(bb);
    Value zv = ctx->builder.create<LLVM::ZeroOp>(ctx->loc(), ty);
    SmallVector<Value, 1> zvals;
    zvals.push_back(zv);
    ctx->builder.create<LLVM::ReturnOp>(ctx->loc(), zvals);
  }
  return gop.getOperation();
}

void *HartMlirLlvmGlobalAddDecl(void *ctx_p, void *mod_p, const char *name_c,
                                void *ty_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  if (auto existing = mod.lookupSymbol<LLVM::GlobalOp>(name_c))
    return existing.getOperation();
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToEnd(mod.getBody());
  Type ty = unwrapType(ty_p);
  auto gop = ctx->builder.create<LLVM::GlobalOp>(
      ctx->loc(), ty, /*isConstant=*/false, LLVM::Linkage::External, name_c,
      Attribute{});
  return gop.getOperation();
}

void HartMlirSetFuncPublic(void *op_p) {
  if (!op_p)
    return;
  Operation *op = unwrapOp(op_p);
  if (auto fn = dyn_cast<func::FuncOp>(op))
    fn.setPublic();
}

void HartMlirSetFuncLinkOnce(void *ctx_p, void *op_p) {
  if (!op_p)
    return;
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Operation *op = unwrapOp(op_p);
  auto linkAttr = LLVM::LinkageAttr::get(&ctx->mlirCtx, LLVM::Linkage::Internal);
  if (auto fn = dyn_cast<func::FuncOp>(op)) {
    fn.setPrivate();
    fn->setAttr("llvm.linkage", linkAttr);
  } else if (auto lfn = dyn_cast<LLVM::LLVMFuncOp>(op)) {
    lfn.setLinkage(LLVM::Linkage::Internal);
  }
}

void *HartMlirLlvmGlobalLookup(void *mod_p, const char *name_c) {
  ModuleOp mod = unwrapMod(mod_p);
  if (auto g = mod.lookupSymbol<LLVM::GlobalOp>(name_c))
    return g.getOperation();
  return nullptr;
}

void HartMlirLlvmGlobalSetLinkage(void *global_op_p, int32_t is_internal) {
  auto g = cast<LLVM::GlobalOp>(unwrapOp(global_op_p));
  g.setLinkage(is_internal ? LLVM::Linkage::Internal : LLVM::Linkage::External);
}

void HartMlirLlvmGlobalSetConstant(void *global_op_p, int32_t is_const) {
  auto g = cast<LLVM::GlobalOp>(unwrapOp(global_op_p));
  g.setConstant(is_const != 0);
}

void *HartMlirLlvmGlobalBeginInit(void *ctx_p, void *global_op_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  auto g = cast<LLVM::GlobalOp>(unwrapOp(global_op_p));
  g.removeValueAttr();
  Region &r = g.getInitializerRegion();
  Block *bb = r.empty() ? ctx->builder.createBlock(&r) : &r.front();
  ctx->builder.setInsertionPointToEnd(bb);
  return bb;
}

static Value cloneValueIntoBlock(OpBuilder &b, Value v,
                                 DenseMap<Value, Value> &cache) {
  if (!v)
    return v;
  Block *curBB = b.getInsertionBlock();
  if (v.getParentBlock() == curBB)
    return v;
  auto it = cache.find(v);
  if (it != cache.end())
    return it->second;
  Operation *def = v.getDefiningOp();
  if (!def)
    return v;
  IRMapping mapping;
  for (Value operand : def->getOperands())
    mapping.map(operand, cloneValueIntoBlock(b, operand, cache));
  Operation *cloned = b.clone(*def, mapping);
  for (unsigned i = 0; i < def->getNumResults(); ++i)
    cache[def->getResult(i)] = cloned->getResult(i);
  return cache[v];
}

void *HartMlirLlvmConstStruct(void *ctx_p, void *struct_ty_p, void **vals_p,
                              uint32_t nvals) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Type ty = unwrapType(struct_ty_p);
  DenseMap<Value, Value> cache;
  Value agg = ctx->builder.create<LLVM::UndefOp>(ctx->loc(), ty);
  for (uint32_t i = 0; i < nvals; ++i) {
    if (vals_p[i]) {
      Value v = cloneValueIntoBlock(ctx->builder, unwrapValue(vals_p[i]), cache);
      agg = ctx->builder.create<LLVM::InsertValueOp>(
          ctx->loc(), agg, v, ArrayRef<int64_t>{i});
    }
  }
  return wrapValue(agg);
}

void *HartMlirLlvmConstArray(void *ctx_p, void *arr_ty_p, void **vals_p,
                             uint32_t nvals) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Type ty = unwrapType(arr_ty_p);
  DenseMap<Value, Value> cache;
  Value agg = ctx->builder.create<LLVM::UndefOp>(ctx->loc(), ty);
  for (uint32_t i = 0; i < nvals; ++i) {
    if (vals_p[i]) {
      Value v = cloneValueIntoBlock(ctx->builder, unwrapValue(vals_p[i]), cache);
      agg = ctx->builder.create<LLVM::InsertValueOp>(
          ctx->loc(), agg, v, ArrayRef<int64_t>{i});
    }
  }
  return wrapValue(agg);
}

void *HartMlirLlvmGlobalAddUnique(void *ctx_p, void *mod_p, const char *prefix_c,
                                  void *ty_p, int32_t is_const,
                                  int32_t is_internal) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  std::string name = std::string(prefix_c ? prefix_c : ".g.") +
                     std::to_string(ctx->strCounter++);
  return HartMlirLlvmGlobalAdd(ctx_p, mod_p, name.c_str(), ty_p, is_const,
                               is_internal);
}

void *HartMlirLlvmGlobalSaveInsert(void *ctx_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  return ctx->builder.getInsertionBlock();
}

void HartMlirLlvmGlobalRestoreInsert(void *ctx_p, void *bb_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  if (bb_p)
    ctx->builder.setInsertionPointToEnd(unwrapBlock(bb_p));
}

void *HartMlirLlvmAddressOf(void *ctx_p, void *op_p) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  Operation *op = unwrapOp(op_p);
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  if (auto g = dyn_cast<LLVM::GlobalOp>(op))
    return wrapValue(ctx->builder.create<LLVM::AddressOfOp>(ctx->loc(), ptrTy, g.getSymName()));
  if (auto f = dyn_cast<LLVM::LLVMFuncOp>(op))
    return wrapValue(ctx->builder.create<LLVM::AddressOfOp>(ctx->loc(), ptrTy, f.getSymName()));
  if (auto f = dyn_cast<func::FuncOp>(op)) {
    Value fnVal = ctx->builder.create<func::ConstantOp>(
        ctx->loc(), f.getFunctionType(), f.getSymName());
    SmallVector<Value, 1> fnVals;
    fnVals.push_back(fnVal);
    return wrapValue(ctx->builder.create<UnrealizedConversionCastOp>(
        ctx->loc(), ptrTy, fnVals).getResult(0));
  }
  return nullptr;
}

void *HartMlirLlvmGlobalStringPtr(void *ctx_p, void *mod_p, const char *data_p,
                                  uint64_t len) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  std::string name = ".str." + std::to_string(ctx->strCounter++);
  std::string bytes;
  bytes.reserve(len + 1);
  if (data_p && len > 0)
    bytes.append(data_p, len);
  bytes.push_back('\0');
  Type i8Ty = ctx->builder.getIntegerType(8);
  Type arrTy = LLVM::LLVMArrayType::get(i8Ty, bytes.size());
  {
    OpBuilder::InsertionGuard guard(ctx->builder);
    ctx->builder.setInsertionPointToEnd(mod.getBody());
    auto strAttr = ctx->builder.getStringAttr(bytes);
    ctx->builder.create<LLVM::GlobalOp>(
        ctx->loc(), arrTy, /*isConstant=*/true, LLVM::Linkage::Internal,
        name, strAttr);
  }
  Type ptrTy = LLVM::LLVMPointerType::get(&ctx->mlirCtx);
  return wrapValue(ctx->builder.create<LLVM::AddressOfOp>(ctx->loc(), ptrTy, name));
}

void *HartMlirLlvmAddBytesGlobal(void *ctx_p, void *mod_p, const char *name_c,
                                 const char *data_p, uint64_t len,
                                 uint32_t align) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);
  std::string bytes;
  if (data_p && len > 0)
    bytes.assign(data_p, len);
  else
    bytes.assign(len, '\0');
  Type i8Ty = ctx->builder.getIntegerType(8);
  Type arrTy = LLVM::LLVMArrayType::get(i8Ty, bytes.size());
  OpBuilder::InsertionGuard guard(ctx->builder);
  ctx->builder.setInsertionPointToEnd(mod.getBody());
  auto gop = ctx->builder.create<LLVM::GlobalOp>(
      ctx->loc(), arrTy, /*isConstant=*/true, LLVM::Linkage::Internal,
      name_c, ctx->builder.getStringAttr(bytes), /*alignment=*/align);
  return gop.getOperation();
}

// ---- Lowering (func + arith + scf + cf + llvm -> LLVM IR -> .o) ----

int32_t HartMlirLowerAndEmitObject(void *ctx_p, void *mod_p, int32_t opt_level,
                                   const char *out_obj_path, char **err_out) {
  auto *ctx = static_cast<HartMlirContext *>(ctx_p);
  ModuleOp mod = unwrapMod(mod_p);

  if (!ctx->tm) {
    if (err_out)
      *err_out = dupCStr("target machine not configured");
    return 1;
  }

  // 1. Lower scf -> cf first
  {
    PassManager pm(&ctx->mlirCtx);
    pm.enableVerifier(false);
    pm.addPass(createSCFToControlFlowPass());
    if (failed(pm.run(mod))) {
      if (err_out)
        *err_out = dupCStr("MLIR scf-to-cf pass failed");
      return 1;
    }
  }

  // 2. Lower arith + cf + func -> llvm together in one conversion pass
  {
    LowerToLLVMOptions options(&ctx->mlirCtx);
    if (ctx->tm)
      options.dataLayout = ctx->dataLayout;
    LLVMTypeConverter typeConverter(&ctx->mlirCtx, options);
    RewritePatternSet patterns(&ctx->mlirCtx);
    arith::populateArithToLLVMConversionPatterns(typeConverter, patterns);
    cf::populateControlFlowToLLVMConversionPatterns(typeConverter, patterns);
    populateFuncToLLVMConversionPatterns(typeConverter, patterns);

    LLVMConversionTarget target(ctx->mlirCtx);
    target.addLegalOp<ModuleOp>();
    target.addIllegalDialect<func::FuncDialect, arith::ArithDialect, cf::ControlFlowDialect>();
    if (failed(applyPartialConversion(mod, target, std::move(patterns)))) {
      if (err_out)
        *err_out = dupCStr("MLIR to LLVM dialect conversion failed");
      return 1;
    }
  }

  // 2b. Ensure any func.return moved into llvm.func during conversion becomes llvm.return
  {
    SmallVector<func::ReturnOp> strayReturns;
    mod.walk([&](func::ReturnOp r) { strayReturns.push_back(r); });
    for (func::ReturnOp r : strayReturns) {
      OpBuilder b(r);
      b.create<LLVM::ReturnOp>(r.getLoc(), r.getOperands());
      r.erase();
    }
  }

  // 2b. Reconcile any unrealized conversion casts (only run pass if present)
  {
    bool hasUnrealized = false;
    mod.walk([&](UnrealizedConversionCastOp) {
      hasUnrealized = true;
      return WalkResult::interrupt();
    });
    if (hasUnrealized) {
      PassManager pm(&ctx->mlirCtx);
      pm.enableVerifier(false);
      pm.addPass(createReconcileUnrealizedCastsPass());
      if (failed(pm.run(mod))) {
        if (err_out)
          *err_out = dupCStr("MLIR reconcile-unrealized-casts pass failed");
        return 1;
      }
    }
  }

  // 2. Translate MLIR LLVM dialect -> LLVM IR
  std::unique_ptr<llvm::Module> llvmMod =
      translateModuleToLLVMIR(mod, ctx->llvmCtx);
  if (!llvmMod) {
    if (err_out)
      *err_out = dupCStr("MLIR to LLVM IR translation failed");
    return 1;
  }

  llvmMod->setDataLayout(ctx->dataLayout);
  llvmMod->setTargetTriple(ctx->tm->getTargetTriple());

  // 3. Verify LLVM IR module (skip at -O0 for faster debug builds)
  if (opt_level > 0) {
    std::string verifyErr;
    llvm::raw_string_ostream vos(verifyErr);
    if (llvm::verifyModule(*llvmMod, &vos)) {
      if (err_out)
        *err_out = dupCStr("LLVM module verification failed: " + verifyErr);
      return 1;
    }
  }

  // 4. Optional optimization passes
  // Hart has no exceptions or stack unwinding; strip unwind tables and mark nounwind.
  for (llvm::Function &F : *llvmMod) {
    if (!F.isDeclaration()) {
      F.setUWTableKind(llvm::UWTableKind::None);
      if (opt_level > 0) {
        F.addFnAttr(llvm::Attribute::NoUnwind);
        if (opt_level >= 3 && F.getName() != "main" && F.hasExternalLinkage()) {
          F.setLinkage(llvm::GlobalValue::InternalLinkage);
        }
      }
    }
  }
  if (opt_level > 0) {
    llvm::LoopAnalysisManager lam;
    llvm::FunctionAnalysisManager fam;
    llvm::CGSCCAnalysisManager cgam;
    llvm::ModuleAnalysisManager mam;
    llvm::PipelineTuningOptions pto;
    if (opt_level >= 3) {
      pto.LoopInterleaving = true;
      pto.LoopVectorization = true;
      pto.SLPVectorization = true;
      pto.LoopUnrolling = true;
      pto.MergeFunctions = true;
      pto.InlinerThreshold = 1000;
    }
    llvm::PassBuilder pb(ctx->tm, pto);
    pb.registerModuleAnalyses(mam);
    pb.registerCGSCCAnalyses(cgam);
    pb.registerFunctionAnalyses(fam);
    pb.registerLoopAnalyses(lam);
    pb.crossRegisterProxies(lam, fam, cgam, mam);
    llvm::OptimizationLevel ol = opt_level == 1
                                     ? llvm::OptimizationLevel::O1
                                     : (opt_level == 2 ? llvm::OptimizationLevel::O2
                                                       : llvm::OptimizationLevel::O3);
    llvm::ModulePassManager mpm = pb.buildPerModuleDefaultPipeline(ol);
    mpm.run(*llvmMod, mam);
  }

  // 5. Emit object file (.o)
  std::error_code ec;
  llvm::raw_fd_ostream dest(out_obj_path, ec, llvm::sys::fs::OF_None);
  if (ec) {
    if (err_out)
      *err_out = dupCStr("failed to open output object file: " + ec.message());
    return 1;
  }
  dest.SetBufferSize(1 << 20);

  llvm::legacy::PassManager cgPm;
  if (ctx->tm->addPassesToEmitFile(cgPm, dest, nullptr,
                                   llvm::CodeGenFileType::ObjectFile)) {
    if (err_out)
      *err_out = dupCStr("target machine cannot emit object file");
    return 1;
  }
  cgPm.run(*llvmMod);
  dest.flush();
  return 0;
}

} // extern "C"
