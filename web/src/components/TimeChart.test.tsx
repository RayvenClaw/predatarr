import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { TimeChart, type ChartDay, type Series } from "./TimeChart";

interface Day extends ChartDay {
  n: number | null;
}

const SERIES: Series<Day>[] = [{ key: "n", label: "N", tone: "s1", value: (d) => d.n }];

function chart(values: (number | null)[]) {
  const days = values.map((n, i) => ({ date: `2026-10-${String(i + 1).padStart(2, "0")}`, n }));
  const { container } = render(<TimeChart days={days} series={SERIES} kind="line" label="N" />);
  return {
    /** The x of each circle: 40 is the left margin, 588 the plot, so a bucket is 588 / n wide. */
    dots: [...container.querySelectorAll("circle")].map((c) => {
      const band = 588 / values.length;
      return Math.round((Number(c.getAttribute("cx")) - 40) / band - 0.5);
    }),
    path: container.querySelector("g path")?.getAttribute("d") ?? "",
  };
}

describe("a line with gaps", () => {
  it("marks a point with no neighbour, which a line alone would not draw", () => {
    const { dots } = chart([null, 3, null, null, 5, null]);
    expect(dots.sort()).toEqual([1, 4]);
  });

  it("marks a stretch's own points only at the end of the line, as before", () => {
    const { dots, path } = chart([1, 2, null, 3, 4, 5]);
    expect(dots).toEqual([5]);
    expect(path.match(/L/g)).toHaveLength(3);
  });

  it("gives a single point one mark", () => {
    expect(chart([7]).dots).toEqual([0]);
  });
});
