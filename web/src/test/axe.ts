import axe from "axe-core";

/**
 * Fails with the rule, the impact and the offending elements when `container` breaks an
 * accessibility rule. jsdom has no layout or painted colours, so the colour-contrast rule is left
 * to `components/tokens.test.ts`, which checks every token pair; the region rule is for whole
 * documents, which a component test never renders.
 */
export async function expectNoAxeViolations(container: Element = document.body) {
  const { violations } = await axe.run(container, {
    rules: { "color-contrast": { enabled: false }, region: { enabled: false } },
  });
  const report = violations.map(
    (v) => `${v.id} (${v.impact}): ${v.help}\n${v.nodes.map((n) => `  ${n.html}`).join("\n")}`,
  );
  if (report.length > 0) throw new Error(`Accessibility violations:\n${report.join("\n")}`);
}
