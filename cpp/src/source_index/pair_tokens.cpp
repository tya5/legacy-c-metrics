#include "source_index/pair_tokens.h"

#include <algorithm>
#include <map>
#include <set>

namespace lcm {
namespace {

bool isStart(DirectiveKind kind) {
  return kind == DirectiveKind::If || kind == DirectiveKind::Ifdef ||
         kind == DirectiveKind::Ifndef;
}

bool isArm(DirectiveKind kind) {
  return kind == DirectiveKind::Elif || kind == DirectiveKind::Else;
}

// What the pair's combinations did: the arms they entered, and the arms of a
// group they took none of (the unwritten `#else`).
struct Needs {
  std::set<uint32_t> entered;
  std::set<uint32_t> skipped;
};

Needs needsOf(const SourceIndex &index, std::uint32_t condition) {
  Needs needs;
  std::vector<char> seen(index.pairConditions.size(), 0);
  std::vector<std::uint32_t> work{condition};
  while (!work.empty()) {
    const auto node = work.back();
    work.pop_back();
    if (node == kNoCondition || seen[node])
      continue;
    seen[node] = 1;
    const auto &each = index.pairConditions[node];
    if (each.kind == PairConditionKind::Arm)
      needs.entered.insert(each.arm);
    else if (each.kind == PairConditionKind::NotArm)
      needs.skipped.insert(each.arm);
    work.push_back(each.first);
    work.push_back(each.second);
  }
  return needs;
}

// A conditional group that starts in the range.
struct Group {
  std::vector<std::uint32_t> arms; // indexes into the file's arms
  bool hasElse = false;
  bool closed = false;
  // The directives stay, with the arms that are not needed emptied.
  bool keepDirectives = true;
  // Every arm is counted: no arm of the group is among those the pair needs.
  bool wholly = true;
};

// What the scan of a range has open: a group, and whether the arm it is in is
// counted. A group started before the range has no `Group`.
struct Open {
  const Group *group;
  bool counted;
  bool insideDropped;
};

} // namespace

std::optional<std::vector<SourceToken>>
selectPairTokens(llvm::ArrayRef<SourceToken> range, const SourceIndex &index,
                 std::uint32_t condition) {
  const auto armAt = [&](size_t token) {
    const auto at = std::lower_bound(
        index.arms.begin(), index.arms.end(), range[token].physicalStart,
        [](const ConditionalArm &arm, size_t start) { return arm.hash < start; });
    return static_cast<std::uint32_t>(at - index.arms.begin());
  };

  // The groups that start in the range, by the token of their `#if`.
  std::map<size_t, Group> groups;
  std::vector<size_t> stack;
  bool conditional = false;
  for (size_t i = 0; i < range.size();) {
    const auto pp = directiveAt(range.drop_front(i));
    if (!pp) {
      ++i;
      continue;
    }
    if (isStart(pp->kind)) {
      conditional = true;
      groups[i].arms.push_back(armAt(i));
      stack.push_back(i);
    } else if (isArm(pp->kind)) {
      conditional = true;
      if (!stack.empty()) {
        auto &group = groups[stack.back()];
        group.arms.push_back(armAt(i));
        group.hasElse |= pp->kind == DirectiveKind::Else;
      }
    } else if (pp->kind == DirectiveKind::Endif) {
      conditional = true;
      if (!stack.empty()) {
        groups[stack.back()].closed = true;
        stack.pop_back();
      }
    }
    i += pp->tokens.size();
  }
  if (!conditional)
    return std::nullopt;

  const auto needs = needsOf(index, condition);
  const auto entered = [&](std::uint32_t arm) {
    return needs.entered.count(arm) != 0;
  };
  for (auto &[start, group] : groups) {
    const auto mentioned = std::any_of(
        group.arms.begin(), group.arms.end(), [&](std::uint32_t arm) {
          return entered(arm) || needs.skipped.count(arm);
        });
    group.wholly = !mentioned;
    if (!mentioned)
      continue;
    const auto counted = static_cast<size_t>(
        std::count_if(group.arms.begin(), group.arms.end(), entered));
    const bool none =
        !group.hasElse &&
        std::any_of(group.arms.begin(), group.arms.end(),
                    [&](std::uint32_t arm) { return needs.skipped.count(arm); });
    // One arm, or none, is the whole group: no directive is left to scan.
    group.keepDirectives = group.closed && counted + (none ? 1 : 0) > 1;
  }

  std::vector<SourceToken> selected;
  std::vector<Open> open;
  const auto dropped = [&] {
    return !open.empty() &&
           std::any_of(open.begin(), open.end(), [](const Open &each) {
             return each.insideDropped || !each.counted;
           });
  };
  const auto copy = [&](const Directive &pp) {
    selected.insert(selected.end(), pp.tokens.begin(), pp.tokens.end());
  };
  for (size_t i = 0; i < range.size();) {
    const auto pp = directiveAt(range.drop_front(i));
    if (!pp) {
      if (!dropped())
        selected.push_back(range[i]);
      ++i;
      continue;
    }
    const auto skippedByParent = dropped();
    if (isStart(pp->kind)) {
      const auto &group = groups.at(i);
      const bool counted = group.wholly || entered(group.arms.front());
      open.push_back({&group, counted, skippedByParent});
      if (group.keepDirectives && !skippedByParent)
        copy(*pp);
    } else if (isArm(pp->kind)) {
      if (open.empty()) {
        // The group began before the range: the range is in an arm before it.
        open.push_back({nullptr, entered(armAt(i)), false});
      } else if (!open.back().group) {
        open.back().counted = entered(armAt(i));
      } else {
        auto &top = open.back();
        top.counted = top.group->wholly || entered(armAt(i));
        if (top.group->keepDirectives && !top.insideDropped)
          copy(*pp);
      }
    } else if (pp->kind == DirectiveKind::Endif) {
      if (!open.empty()) {
        const auto top = open.back();
        open.pop_back();
        if (top.group && top.group->keepDirectives && !top.insideDropped)
          copy(*pp);
      }
    } else if (!skippedByParent) {
      copy(*pp);
    }
    i += pp->tokens.size();
  }
  return selected;
}

} // namespace lcm
