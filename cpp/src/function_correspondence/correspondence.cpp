#include "function_correspondence/correspondence.h"

#include <map>
#include <tuple>
#include <utility>

namespace lcm {
namespace {

using Key = std::tuple<std::size_t, std::size_t, std::size_t>;

Key key(const DefinitionAnchors &anchors) {
  return {anchors.name, anchors.bodyOpen, anchors.bodyClose};
}

Key key(const WrittenAnchors &anchors) {
  return {anchors.name, anchors.bodyOpen, anchors.bodyClose};
}

bool ordered(const WrittenAnchors &anchors, std::size_t size) {
  // The name and both braces must be distinct, in-buffer tokens.
  return anchors.name < anchors.bodyOpen &&
         anchors.bodyOpen < anchors.bodyClose && anchors.bodyClose < size;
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
    if (candidate.directAnchors &&
        ordered(*candidate.directAnchors, effective.bytes.size()))
      add(expanded, key(*candidate.directAnchors), i);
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
    // Check uniqueness before eligibility: even a competing candidate with a
    // mismatching name disqualifies the same key.
    if (candidate.name == definition.name)
      pairs.push_back({i, it->second.index});
  }
  return pairs;
}

} // namespace lcm
