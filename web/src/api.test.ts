import { it, expect } from "vitest";
import { validLink, type Link } from "./api";
it("rejects duplicate paths, self-edges and indirect cycles", () => {
  const links: Link[] = [
    { from: "a", to: "b", on: "failure" },
    { from: "b", to: "c", on: "success" },
  ];
  for (const [a, b] of [
    ["c", "a"],
    ["b", "b"],
    ["a", "b"],
  ])
    expect(validLink(links, a, b, "failure")).toBe(false);
  expect(validLink(links, "a", "c", "success")).toBe(true);
});

import { afterEach, vi } from "vitest";
import { api, act, busy, error, token } from "./api";

afterEach(() => {
  vi.unstubAllGlobals();
  token.value = "";
  error.value = "";
});
it("clears expired sessions and reports the server error", async () => {
  token.value = "synthetic";
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValue(Response.json({ error: "Expired" }, { status: 401 })),
  );
  await expect(api("jobs")).rejects.toThrow("Expired");
  expect(token.value).toBe("");
});
it("uploads raw bytes with bearer authorization", async () => {
  const fetch = vi.fn().mockResolvedValue(Response.json({ id: "job" }));
  vi.stubGlobal("fetch", fetch);
  const file = new File(["data"], "input.txt");
  token.value = "fixture";
  await expect(
    api("workflows/w/run?name=input.txt", "POST", file),
  ).resolves.toEqual({ id: "job" });
  expect(fetch).toHaveBeenCalledWith("/api/v1/workflows/w/run?name=input.txt", {
    method: "POST",
    body: file,
    headers: { Authorization: "Bearer fixture" },
  });
});
it("prevents double submission and releases the form after failure", async () => {
  const nested = vi.fn();
  await act(async () => {
    expect(busy.value).toBe(true);
    await act(nested);
    throw Error("Rejected");
  });
  expect(nested).not.toHaveBeenCalled();
  expect(busy.value).toBe(false);
  expect(error.value).toContain("Rejected");
});
