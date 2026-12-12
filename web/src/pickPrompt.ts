// Keep browser inspection and local inference on exactly the same prompt.
export function pickMessages(
  project: string,
  changed: string[],
  failed: string[] | undefined,
  arm: "full" | "short" | "history",
  paths: string[],
) {
  const prompt =
    "One file was omitted from a multi-file code change. Select the single most likely missing file from the candidates. Reply with only its integer ID.";
  const context = [
    "Project: " + project,
    "Changed: " + changed.join(", "),
    ...(failed ? ["Failing tests: " + failed.join(", ")] : []),
    arm === "full"
      ? "Candidates (alphabetical):"
      : arm === "history"
        ? "Candidates (ranked by prior Git changes, most likely first):"
        : "Candidates (ranked by prior Git changes and code links, most likely first):",
    ...paths.map((p, i) => i + 1 + " " + p),
  ].join("\n");
  return [
    { role: "system", content: prompt },
    { role: "user", content: context },
  ];
}

// Match History::learn and the native co-change baseline. Keep the budget fixed
// by breaking ties (including zero evidence) in path order.
export function gitPicks(
  snapshot: { paths: string[]; commits: [string, number[]][] },
  changed: string[],
) {
  const { paths, commits } = snapshot;
  const churn = paths.map(() => 0);
  for (const [, fs] of commits) for (const i of fs) churn[i]++;
  const score = paths.map(() => 0);
  for (const path of changed) {
    const from = paths.indexOf(path);
    const counts = paths.map(() => 0);
    for (const [, fs] of commits)
      if (fs.length <= 40 && fs.includes(from)) for (const i of fs) counts[i]++;
    counts.forEach((n, i) => {
      if (n) score[i] += n / Math.max(churn[from], churn[i]);
    });
  }
  return paths
    .map((path, i) => ({ path, score: score[i] }))
    .filter((x) => !changed.includes(x.path))
    .sort((a, b) => b.score - a.score || (a.path < b.path ? -1 : 1))
    .slice(0, 5);
}
