#include "profile/compile_invocation.h"

#include "profile/builtin_headers.h"
#include "profile/profile_analysis.h"

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticDriver.h"
#include "clang/Basic/DiagnosticOptions.h"
#include "clang/Driver/Compilation.h"
#include "clang/Driver/Driver.h"
#include "clang/Driver/Job.h"
#include "clang/Driver/Options.h"
#include "clang/Driver/Tool.h"
#include "clang/Driver/ToolChain.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "llvm/ADT/STLExtras.h"
#include "llvm/Option/ArgList.h"
#include "llvm/Option/OptTable.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/TargetSelect.h"
#include "llvm/Support/VirtualFileSystem.h"
#include "llvm/TargetParser/Host.h"

namespace lcm {
namespace {

using namespace clang;
namespace options = driver::options;

// Records why Clang rejects the command. clang-cl only warns about an unknown
// argument; ADR-003 forbids ignoring it silently.
class RejectionCollector final : public DiagnosticConsumer {
public:
  explicit RejectionCollector(std::vector<std::string> &messages)
      : messages(messages) {}

  void HandleDiagnostic(DiagnosticsEngine::Level level,
                        const Diagnostic &info) override {
    DiagnosticConsumer::HandleDiagnostic(level, info);
    const auto id = info.getID();
    if (level < DiagnosticsEngine::Error &&
        id != diag::warn_drv_unknown_argument_clang_cl &&
        id != diag::warn_drv_unknown_argument_clang_cl_with_suggestion)
      return;
    llvm::SmallString<128> message;
    info.FormatDiagnostic(message);
    messages.push_back(message.str().str());
  }

private:
  std::vector<std::string> &messages;
};

// Clang's driver also adds include directories from the host environment
// (CPATH, C_INCLUDE_PATH, ...) to the frontend command. Keep such a frontend
// option only when the command itself spells it with the same value, so the
// search path is exactly ADR-016's list.
void renderWithoutHostIncludes(const llvm::opt::InputArgList &frontend,
                               const llvm::opt::InputArgList &command,
                               llvm::opt::ArgStringList &out) {
  const unsigned environmentOptions[] = {
      options::OPT_I, options::OPT_c_isystem, options::OPT_cxx_isystem,
      options::OPT_objc_isystem, options::OPT_objcxx_isystem};
  for (const llvm::opt::Arg *arg : frontend) {
    const auto id = arg->getOption().getID();
    if (llvm::is_contained(environmentOptions, id) &&
        !llvm::is_contained(command.getAllArgValues(id), arg->getValue()))
      continue;
    arg->render(frontend, out);
  }
}

// Clang's compiler driver takes the target from a compiler-name prefix
// (arm-none-eabi-gcc) when the prefix names a registered target. Only the
// target infos are registered for that check; analysis generates no code.
void registerTargetInfos() {
  static const bool registered = [] {
    llvm::InitializeAllTargetInfos();
    return true;
  }();
  (void)registered;
}

// ADR-084 condition 1, ADR-111: the program name is GCC, with or without a
// target prefix and a version (`gcc`, `arm-none-eabi-gcc-13`, `gcc.exe`).
bool isGcc(const driver::ParsedClangName &name) {
  return name.ModeSuffix == "gcc";
}

// ADR-111 supplement: Apple's developer tools name Clang `gcc`, so a bare `gcc`
// (no target prefix, no version) that compiles for an Apple OS is Clang.
// `gcc-14` is a GCC there too; `getTargetAndModeFromProgramName` drops the
// version, so the file name is read.
bool isAppleClang(llvm::StringRef program,
                  const llvm::opt::InputArgList &command) {
  if (llvm::sys::path::stem(program) != "gcc")
    return false;
  const auto host = llvm::sys::getDefaultTargetTriple();
  const llvm::Triple target(llvm::Triple::normalize(
      command.getLastArgValue(options::OPT_target, host)));
  return target.isOSDarwin();
}

// ADR-111: the macros by which Clang 18.1.8 says it is Clang, every one
// starting with `__clang` that it predefines (the same on every target).
constexpr const char *kClangIdentity[] = {
    "-U__clang__",
    "-U__clang_literal_encoding__",
    "-U__clang_major__",
    "-U__clang_minor__",
    "-U__clang_patchlevel__",
    "-U__clang_version__",
    "-U__clang_wide_literal_encoding__",
};

// ADR-084: a bare-metal ARM GCC makes an enum the smallest integer type that
// holds its values (the AAPCS default); Clang makes it an int on that target.
bool gccMakesShortEnums(const driver::ParsedClangName &name,
                        const llvm::opt::InputArgList &command) {
  if (!isGcc(name) || !name.TargetIsValid)
    return false;
  const llvm::Triple target(llvm::Triple::normalize(name.TargetPrefix));
  return (target.isARM() || target.isThumb()) && target.isOSUnknown() &&
         (target.getEnvironment() == llvm::Triple::EABI ||
          target.getEnvironment() == llvm::Triple::EABIHF) &&
         command.getLastArgValue(options::OPT_mabi_EQ, "aapcs") == "aapcs";
}

} // namespace

std::shared_ptr<CompilerInvocation>
createCompileInvocation(const ProfileInput &input,
                        llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> fs,
                        std::vector<std::string> &rejections) {
  RejectionCollector collector(rejections);
  DiagnosticsEngine diagnostics(new DiagnosticIDs, new DiagnosticOptions,
                                &collector, /*ShouldOwnClient=*/false);
  const auto rejected = [&](const char *message) {
    if (rejections.empty())
      rejections.emplace_back(message);
    return nullptr;
  };

  std::vector<const char *> argv;
  for (const auto &argument : input.arguments)
    argv.push_back(argument.c_str());
  const auto commandArgs = llvm::ArrayRef(argv).drop_front();
  const bool cl =
      driver::IsClangCL(driver::getDriverMode(argv.front(), commandArgs));
  const auto &table = driver::getDriverOptTable();
  unsigned missingIndex = 0, missingCount = 0;
  const auto command = table.ParseArgs(
      commandArgs, missingIndex, missingCount,
      llvm::opt::Visibility(cl ? options::CLOption : options::ClangOption));

  // Only a syntax-only frontend job; no configuration files from the host.
  std::vector<std::string> added{"-fsyntax-only", "--no-default-config"};
  // ADR-016: without a sysroot in the command, never search the host's
  // standard system directories.
  if (!command.hasArg(options::OPT__sysroot_EQ, options::OPT_isysroot))
    added.emplace_back(cl ? "/X" : "-nostdlibinc");
  for (const auto &dir : input.systemIncludes) {
    added.emplace_back(cl ? "/external:I" : "-isystem");
    added.push_back(dir);
  }
  // Insert before "--", after which every argument is an input.
  const auto end = llvm::find_if(
      argv, [](const char *arg) { return llvm::StringRef(arg) == "--"; });
  const auto at = argv.insert(end, added.size(), nullptr);
  for (std::size_t i = 0; i < added.size(); ++i)
    at[i] = added[i].c_str();

  // As Clang's own driver does, put the name's target first so that a
  // --target in the command overrides it.
  registerTargetInfos();
  const auto name = driver::ToolChain::getTargetAndModeFromProgramName(argv.front());
  if (name.TargetIsValid)
    argv.insert(argv.begin() + 1, {"-target", name.TargetPrefix.c_str()});
  // Before the command's arguments, so its own -f(no-)short-enums wins.
  if (gccMakesShortEnums(name, command))
    argv.insert(argv.begin() + 1, "-fshort-enums");
  // ADR-111: a GCC command reads the arms GCC compiles. Before the command's
  // arguments, so its own -D of these macros wins.
  if (isGcc(name) && !isAppleClang(input.arguments.front(), command))
    argv.insert(argv.begin() + 1, std::begin(kClangIdentity),
                std::end(kClangIdentity));

  driver::Driver driver(argv.front(), llvm::sys::getDefaultTargetTriple(),
                        diagnostics, "lcm", fs);
  // ADR-037: the builtin headers embedded in the executable.
  driver.ResourceDir = builtinResourceDir().str();
  // The engine reads the main file itself; argv names it as written.
  driver.setCheckInputsExist(false);
  std::unique_ptr<driver::Compilation> compilation(
      driver.BuildCompilation(argv));
  if (!compilation || !rejections.empty())
    return rejected("Clang cannot build a frontend command");
  const auto &jobs = compilation->getJobs();
  if (jobs.size() != 1 ||
      llvm::StringRef(jobs.begin()->getCreator().getName()) != "clang")
    return rejected("the command is not exactly one C compilation");

  const auto &frontendArgs = jobs.begin()->getArguments();
  auto frontend = table.ParseArgs(frontendArgs, missingIndex, missingCount,
                                  llvm::opt::Visibility(options::CC1Option));
  llvm::opt::ArgStringList restricted;
  renderWithoutHostIncludes(frontend, command, restricted);

  auto invocation = std::make_shared<CompilerInvocation>();
  if (!CompilerInvocation::CreateFromArgs(*invocation, restricted, diagnostics,
                                          argv.front()) ||
      !rejections.empty())
    return rejected("Clang rejects the frontend command");
  // Analysis writes no build outputs, and warnings never affect E (ADR-016):
  // the command's -W/-w/-Werror are dropped and the warnings are mapped to
  // ignored one by one (`mapWarnings`), not all at once by this flag, which
  // would also stop the flow-sensitive checks that ADR-069 records.
  invocation->getDependencyOutputOpts() = DependencyOutputOptions();
  auto &diagnosticOptions = invocation->getDiagnosticOpts();
  diagnosticOptions.IgnoreWarnings = false;
  diagnosticOptions.Warnings.clear();
  diagnosticOptions.Remarks.clear();
  invocation->getFileSystemOpts().WorkingDir = input.directory;
  return invocation;
}

} // namespace lcm
