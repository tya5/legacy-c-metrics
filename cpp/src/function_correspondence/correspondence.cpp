#include "function_correspondence/correspondence.h"

#include <map>
#include <utility>
#include <vector>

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

using Candidates = std::map<Key, std::vector<std::size_t>>;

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
    written[key(definitions[i].anchors)].push_back(i);
  for (std::size_t i = 0; i < effective.definitions.size(); ++i) {
    const auto &candidate = effective.definitions[i];
    if (candidate.braces && ordered(*candidate.braces, effective.bytes.size()))
      expanded[key(*candidate.braces)].push_back(i);
  }

  std::vector<FunctionCorrespondence> pairs;
  for (std::size_t i = 0; i < definitions.size(); ++i) {
    const auto &definition = definitions[i];
    const auto anchors = key(definition.anchors);
    if (written.at(anchors).size() > 1)
      continue;
    const auto it = expanded.find(anchors);
    if (it == expanded.end())
      continue;
    for (const auto effectiveIndex : it->second)
      pairs.push_back({i, effectiveIndex});
  }
  return pairs;
}

} // namespace lcm
