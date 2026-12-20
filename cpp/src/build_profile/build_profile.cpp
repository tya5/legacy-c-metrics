#include "build_profile/build_profile.h"

#include "llvm/ADT/DenseSet.h"
#include "llvm/TargetParser/Triple.h"

namespace lcm {
namespace {

bool relativePath(llvm::StringRef path) {
  if (path.empty() || path.find_first_of("\\:") != llvm::StringRef::npos ||
      path.contains('\0'))
    return false;
  while (true) {
    const auto [part, rest] = path.split('/');
    if (part.empty() || part == "." || part == "..")
      return false;
    if (part == path)
      return true;
    path = rest;
  }
}

bool macroName(llvm::StringRef name) {
  auto letter = [](char c) {
    return (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_';
  };
  return !name.empty() && letter(name.front()) &&
         llvm::all_of(name.drop_front(), [&](char c) {
           return letter(c) || (c >= '0' && c <= '9');
         });
}

bool virtualDirectory(llvm::StringRef directory) {
  return (directory == "/project" || directory.starts_with("/project/")) &&
         relativePath(directory.drop_front());
}

bool macroDefinition(llvm::StringRef definition) {
  return !definition.contains('\0') && !definition.rtrim().ends_with("\\") &&
         definition.find_first_of("\r\n") == llvm::StringRef::npos;
}

} // namespace

std::optional<BuildProfile> BuildProfile::parse(const llvm::json::Object &data,
                                                llvm::StringRef main,
                                                TargetCheck check) {
  const auto language = data.getString("language");
  const auto target = data.getString("target");
  const auto directory = data.getString("directory");
  const auto *includeRoots = data.getArray("include_roots");
  const auto *macros = data.getArray("macros");
  const auto *files = data.getArray("files");
  if (data.size() != 6 || language != llvm::StringRef("gnu17") || !target ||
      target->empty() || target->contains('\0') || !directory ||
      !virtualDirectory(*directory) || !includeRoots || !macros || !files ||
      !relativePath(main))
    return std::nullopt;
  BuildProfile profile;
  profile.target = llvm::Triple::normalize(*target);
  if (check == TargetCheck::KnownArchitecture &&
      llvm::Triple(profile.target).getArch() == llvm::Triple::UnknownArch)
    return std::nullopt;
  profile.directory = *directory;
  profile.mainPath = main;
  for (const auto &root : *includeRoots) {
    const auto path = root.getAsString();
    if (!path || !isValidIncludeRoot(*path))
      return std::nullopt;
    profile.includeRoots.push_back(*path);
  }
  for (const auto &macro : *macros) {
    const auto *entry = macro.getAsObject();
    if (!entry)
      return std::nullopt;
    const auto op = entry->getString("op");
    const auto name = entry->getString("name");
    const auto definition = entry->getString("definition");
    if (!name || !macroName(*name) ||
        !((op == llvm::StringRef("undef") && entry->size() == 2) ||
          (op == llvm::StringRef("define") && entry->size() == 3 &&
           definition && macroDefinition(*definition))))
      return std::nullopt;
    profile.macros.push_back({*name, definition});
  }
  llvm::DenseSet<llvm::StringRef> seen;
  for (const auto &file : *files) {
    const auto *entry = file.getAsObject();
    if (!entry || entry->size() != 2)
      return std::nullopt;
    const auto path = entry->getString("path");
    const auto content = entry->getString("content");
    if (!path || !relativePath(*path) || !content || !seen.insert(*path).second)
      return std::nullopt;
    if (*path == main)
      profile.mainContent = *content;
    profile.files.push_back({*path, *content});
  }
  // A virtual file cannot also be an ancestor directory of a second file.
  for (const auto &file : profile.files)
    for (size_t end = file.path.find('/'); end != llvm::StringRef::npos;
         end = file.path.find('/', end + 1))
      if (seen.contains(file.path.take_front(end)))
        return std::nullopt;
  if (!seen.contains(main))
    return std::nullopt;
  return profile;
}

bool BuildProfile::hasValidSnapshotInputs() const {
  if (!virtualDirectory(directory) || !relativePath(mainPath))
    return false;
  for (const auto &macro : macros)
    if (!macroName(macro.name) ||
        (macro.definition && !macroDefinition(*macro.definition)))
      return false;
  llvm::DenseSet<llvm::StringRef> seen;
  for (const auto &file : files)
    if (!relativePath(file.path) || !seen.insert(file.path).second)
      return false;
  return seen.contains(mainPath);
}

bool BuildProfile::isValidIncludeRoot(llvm::StringRef root) {
  return root == "." || relativePath(root);
}

std::string BuildProfile::nativePath(llvm::StringRef relative) const {
  // A virtual drive gives LLVM an absolute path on Windows too. No host
  // filesystem is mounted. Serialized locations keep the portable POSIX name.
#ifdef _WIN32
  std::string path = "C:" + directory.str();
#else
  std::string path = directory.str();
#endif
  if (relative != ".") {
    path += '/';
    path += relative.str();
  }
  return path;
}

} // namespace lcm
