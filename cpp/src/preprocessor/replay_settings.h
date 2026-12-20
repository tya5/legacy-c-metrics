#ifndef LCM_REPLAY_SETTINGS_H
#define LCM_REPLAY_SETTINGS_H

#include <optional>
#include <string>
#include <vector>

namespace lcm {

enum class ReplayTargetInitialization {
  NotAttempted,
  Initialized,
  ClangUnknownTriple,
  FailedUnclassified
};

struct ReplayTargetSettings {
  // Invocation input (normalized by BuildProfile::parse if that entry is used).
  // An empty input is distinct from an unknown outcome.
  std::string requestedTriple;
  ReplayTargetInitialization initialization =
      ReplayTargetInitialization::NotAttempted;
  std::optional<std::string> actualTriple;
};

struct ReplayInvocationSettings {
  enum class Language { GnuC17 };
  Language requestedLanguage;
  std::vector<std::string>
      requestedRoots; // Invocation order and path spelling.
  bool builtinHeaders;
  bool systemHeaders;
  bool cxxSystemHeaders;
  bool predefines;
  bool forcedIncludes;
  bool remaps;
  bool pchOrPreamble;
  bool explicitModuleInputs;
  bool prebuiltImplicitModules;
  bool implicitModuleMaps;
  bool moduleCachePathConfigured;
  bool vfsOverlays;
};

enum class ReplayVfsBinding { SnapshotInMemory, Unconfirmed };
struct ReplayVfsSettings {
  ReplayVfsBinding binding;
  std::optional<std::string> workingDirectory;
};
enum class ReplaySearchRootKind { Directory, HeaderMap, Framework, Unknown };

struct ReplaySearchRoot {
  // DirectoryLookup spelling when available; not a canonical name or join key.
  std::optional<std::string> path;
  ReplaySearchRootKind kind;
};

struct ReplayPreprocessorSettings {
  // At PP initialization, after TargetInfo::adjust, before lexing the TU.
  bool gnu17Standard;
  bool c17;
  bool gnuMode;
  bool cxx;
  bool objc;
  bool modules;
  bool cxxModules;
  bool implicitModules;
  bool moduleApiNotes;
  bool pragmasEnabled;
  std::vector<ReplaySearchRoot>
      roots; // Realized HeaderSearch order, not all lookup paths.
};

struct ReplayExternalSources {
  // At Sema initialization only, not a claim about later source-driven loads.
  bool ast;
  bool sema;
  bool preprocessor;
};

struct ReplayEffectiveSettings {
  ReplayTargetSettings target;
  std::optional<ReplayInvocationSettings> invocation;
  // Confirmed by identity of the FileManager's FS with the single populated
  // InMemoryFileSystem. No assertion about calls outside this FileManager.
  std::optional<ReplayVfsSettings> vfs;
  std::optional<ReplayPreprocessorSettings> preprocessor;
  std::optional<ReplayExternalSources> externalSources;
};

} // namespace lcm
#endif
