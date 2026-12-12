const params = new URLSearchParams(location.search);
const workspace =
  ["workspace", "case", "guide", "story", "pr"].some((key) =>
    params.has(key),
  ) ||
  (location.hash &&
    !location.hash.startsWith("#slide-") &&
    location.hash !== "#presentation");
if (workspace) {
  const template = document.querySelector<HTMLTemplateElement>("#workspace")!;
  document.body.replaceChildren(template.content);
  void import("./workspace");
} else {
  void import("./presentation");
}
