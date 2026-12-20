#include "function_correspondence/correspondence.h"

#include <map>
#include <tuple>
#include <utility>

namespace lcm {
namespace {

using Key = std::tuple<std::size_t, std::size_t, std::size_t, std::size_t>;

Key key(const DefinitionAnchors &anchors) {
  return {anchors.declaration, anchors.name, anchors.bodyOpen,
          anchors.bodyClose};
}

bool ordered(const DefinitionAnchors &anchors, std::size_t size) {
  // The first declaration token can itself be the function name in some C
  // dialects. The name and both braces must be distinct, in-buffer tokens.
  return anchors.declaration <= anchors.name &&
         anchors.name < anchors.bodyOpen &&
         anchors.bodyOpen < anchors.bodyClose && anchors.bodyClose < size;
}

struct CandidateSlot {
  std::size_t index;
  bool duplicate = false;
};

using Candidates = std::map<Key, CandidateSlot>;

void add(Candidates &candidates, const DefinitionAnchors &anchors,
         std::size_t index) {
  auto [it, inserted] =
      candidates.try_emplace(key(anchors), CandidateSlot{index});
  if (!inserted)
    it->second.duplicate = true;
}

} // namespace

IndexedMain::IndexedMain(std::string bytes)
    : main(std::move(bytes)), source(indexSource(main)) {}

std::vector<FunctionCorrespondence> matchFunctions(const IndexedMain &source,
                                                   EffectiveMain effective) {
  if (source.bytes() != effective.bytes)
    return {};

  Candidates written, expanded;
  const auto &definitions = source.index().functions;
  for (std::size_t i = 0; i < definitions.size(); ++i)
    add(written, definitions[i].anchors, i);
  for (std::size_t i = 0; i < effective.definitions.size(); ++i) {
    const auto &candidate = effective.definitions[i];
    if (candidate.directAnchors &&
        ordered(*candidate.directAnchors, effective.bytes.size()))
      add(expanded, *candidate.directAnchors, i);
  }

  std::vector<FunctionCorrespondence> pairs;
  for (std::size_t i = 0; i < definitions.size(); ++i) {
    const auto &definition = definitions[i];
    const auto anchors = key(definition.anchors);
    if (written.at(anchors).duplicate)
      continue;
    const auto it = expanded.find(anchors);
    if (it == expanded.end() || it->second.duplicate)
      continue;
    const auto &candidate = effective.definitions[it->second.index];
    // Check uniqueness before eligibility: even a competing candidate with
    // an unproven header or mismatching name disqualifies the same key.
    if (candidate.headerMacros == HeaderMacroEvidence::NoExpansion &&
        candidate.name == definition.name)
      pairs.push_back({i, it->second.index});
  }
  return pairs;
}

} // namespace lcm
