#include "function_correspondence/correspondence.h"

#include <map>
#include <utility>

namespace lcm {
namespace {

using Key = std::pair<std::size_t, std::size_t>;

Key key(const DefinitionAnchors &anchors) {
  return {anchors.bodyOpen, anchors.bodyClose};
}

Key key(const BodyBraces &braces) { return {braces.open, braces.close}; }

bool ordered(const BodyBraces &braces, std::size_t size) {
  // Both braces must be distinct, in-buffer tokens.
  return braces.open < braces.close && braces.close < size;
}

struct CandidateSlot {
  std::size_t index;
  bool duplicate = false;
};

using Candidates = std::map<Key, CandidateSlot>;

void add(Candidates &candidates, Key anchors, std::size_t index) {
  auto [it, inserted] = candidates.try_emplace(anchors, CandidateSlot{index});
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
    add(written, key(definitions[i].anchors), i);
  for (std::size_t i = 0; i < effective.definitions.size(); ++i) {
    const auto &candidate = effective.definitions[i];
    if (candidate.braces && ordered(*candidate.braces, effective.bytes.size()))
      add(expanded, key(*candidate.braces), i);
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
    pairs.push_back({i, it->second.index});
  }
  return pairs;
}

} // namespace lcm
