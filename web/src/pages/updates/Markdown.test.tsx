import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Markdown } from "./Markdown";

const BASE = "https://github.com/RayvenClaw/predatarr/blob/v7.1.0/";
const html = (text: string) =>
  [...(render(<Markdown text={text} base={BASE} />).container.firstElementChild?.children ?? [])]
    // eslint-disable-next-line no-restricted-properties -- read only, to compare what was built
    .map((e) => e.outerHTML)
    .join("");

describe("the Markdown of release notes", () => {
  it("shows headings, paragraphs and lists, also wrapped and nested ones", () => {
    expect(
      html(
        "Intro over\ntwo lines.\n\n## Added\n\n- **One** that\n  goes on\n- Two:\n  - inner\n    more\n- Three\n\n1. first\n2. second",
      ),
    ).toBe(
      "<p>Intro over two lines.</p><h4>Added</h4><ul><li><strong>One</strong> that goes on</li><li>Two:<ul><li>inner more</li></ul></li><li>Three</li></ul><ol><li>first</li><li>second</li></ol>",
    );
  });

  it("leaves the star of *arr alone and sets real italics", () => {
    expect(html("until the *arr answers, past *Actions per scan* of the *arr")).toBe(
      "<p>until the *arr answers, past <em>Actions per scan</em> of the *arr</p>",
    );
  });

  it("shows code as written", () => {
    expect(html("`a *b* [c](d)`\n\n```sh\nx  y\n\n- z\n```\nend")).toBe(
      "<p><code>a *b* [c](d)</code></p><pre><code>x  y\n\n- z</code></pre><p>end</p>",
    );
  });

  it("opens https links only, those without a host in the repository", () => {
    const links = (text: string) => {
      const { container } = render(<Markdown text={text} base={BASE} />);
      return [...container.querySelectorAll("a")].map((a) => a.getAttribute("href"));
    };
    expect(links("([spec](docs/specs/a.md#b)), https://example.com/x.")).toEqual([
      `${BASE}docs/specs/a.md#b`,
      "https://example.com/x",
    ]);
    expect(links("[a](javascript:alert(1)) [b](http://x.test/) [c](data:text/html,x)")).toEqual([]);
  });

  it("never makes markup of what a note says", () => {
    expect(html('<img src=x onerror="x"> <!-- gone -->')).toBe(
      '<p>&lt;img src=x onerror="x"&gt;</p>',
    );
  });
});
