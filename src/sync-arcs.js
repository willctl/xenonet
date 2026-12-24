// Which sessions working at the same time in the same project the map joins
// with an arc: two get one, more a ring in the order of their ids, so a
// project has at most as many arcs as sessions and one that comes or goes
// moves two of them. `homeOf(id)` is the project a session is in.
export function syncPairs(ids, homeOf) {
  const groups = new Map();
  for (const id of ids) {
    const home = homeOf(id);
    if (!home) continue;
    if (!groups.has(home)) groups.set(home, []);
    groups.get(home).push(id);
  }
  const pairs = [];
  for (const group of groups.values()) {
    group.sort();
    const n = group.length;
    for (let i = 0; i < (n > 2 ? n : n - 1); i++) pairs.push([group[i], group[(i + 1) % n]]);
  }
  return pairs;
}
