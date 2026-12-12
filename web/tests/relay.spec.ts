import { test, expect } from "@playwright/test";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, writeFile, mkdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import AxeBuilder from "@axe-core/playwright";
test("configure, publish and run a hotfolder", async ({ page, request }) => {
  const data = await mkdtemp(tmpdir() + "/relay-web-");
  const child = spawn(
    process.env.RELAY_BINARY || "../target/debug/relay",
    ["--data", data, "serve", "--bind", "127.0.0.1:19876"],
    { stdio: "inherit" },
  );
  try {
    await expect
      .poll(async () => {
        if (child.exitCode !== null) throw Error("Relay exited");
        return request
          .get("/api/v1/setup")
          .then((r) => r.json())
          .catch(() => null);
      })
      .toEqual({ required: true });
    page.on("pageerror", console.error);
    page.on("response", (res) => {
      if (res.status() >= 400) console.error(res.status(), res.url());
    });
    await page.setViewportSize({ width: 1440, height: 940 });
    await page.goto("/");
    const signIn = async (name: string) => {
      await page.getByLabel("Username").fill("operator");
      await page.getByLabel("Password").fill("synthetic-demo-42");
      await page.getByRole("button", { name }).click();
      await expect(
        page.getByRole("heading", { name: "Overview" }),
      ).toBeVisible();
    };
    await signIn("Create administrator");
    await page.getByTitle("Sign out").click();
    await signIn("Sign in");
    await page.getByRole("link", { name: "New workflow" }).click();
    await page.getByLabel("Workflow name").fill("Route incoming files");
    await page.getByLabel("Inbox subfolder").fill("incoming");
    await page.getByRole("button", { name: "Extension", exact: true }).click();
    await page.getByRole("button", { name: "Local delivery" }).click();
    await expect(page.getByLabel("folder *")).toHaveValue("done");
    const shot = async (name: string) => {
      if (process.env.RELAY_SHOTS)
        await page.screenshot({ path: "../docs/" + name + ".png" });
    };
    await page.waitForTimeout(500);
    const source = page.locator(".vue-flow__handle.source").first();
    const target = page.locator(".vue-flow__handle.target").last();
    await source.dragTo(target);
    await expect(page.locator(".vue-flow__edge")).toHaveCount(1);
    await page.getByLabel("Workflow name").scrollIntoViewIfNeeded();
    await shot("designer");
    await page.getByRole("button", { name: "Publish" }).click();
    await expect(page.getByTitle("Pause")).toBeVisible();
    await mkdir(data + "/inbox/incoming", { recursive: true });
    await writeFile(data + "/inbox/incoming/manifest.csv", "id,rate\n4,12\n");
    await page.getByRole("link", { name: "Overview" }).click();
    await expect(page.getByText("completed", { exact: true })).toBeVisible({
      timeout: 20000,
    });
    expect(await readFile(data + "/outbox/done/manifest.csv", "utf8")).toBe(
      "id,rate\n4,12\n",
    );
    await expect(page.getByText("13 B stored")).toBeVisible({ timeout: 9000 });
    for (const width of [1440, 820, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await shot("overview-" + width);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
      ).toBeLessThanOrEqual(width);
    }
    const result = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa"])
      .analyze();
    expect(
      result.violations.map((v) => [v.id, v.nodes.map((n) => n.target)]),
    ).toEqual([]);
    await page.setViewportSize({ width: 1440, height: 940 });
    await page.locator("tbody tr a").first().click();
    await expect(
      page.getByRole("heading", { name: "Execution graph" }),
    ).toBeVisible();
    await expect(page.locator(".graph .vue-flow__node .completed")).toHaveCount(
      2,
    );
    await expect(page.locator(".graph .vue-flow__edge")).toHaveCount(1);
    await shot("run");
    await page.getByRole("link", { name: "Backups" }).click();
    page.on("dialog", (dialog) => dialog.accept());
    await page.getByRole("button", { name: "Create backup" }).click();
    await expect(page.getByRole("status")).toContainText("Verified backup");
    await page.getByRole("button", { name: "Restore copy" }).click();
    await expect(page.getByRole("status")).toContainText(
      "Live data is unchanged",
    );
    await shot("backups");
    await page.getByRole("link", { name: "Users" }).click();
    await page.getByLabel("Username").fill("observer");
    await page.getByLabel("Password").fill(crypto.randomUUID());
    await page.getByRole("button", { name: "Add user" }).click();
    await page.getByRole("button", { name: "Edit access" }).click();
    await page
      .getByRole("combobox", { name: "Access", exact: true })
      .selectOption({ label: "Disabled" });
    await page.getByRole("button", { name: "Save access" }).click();
    await expect(
      page
        .getByRole("row")
        .filter({ hasText: "observer" })
        .getByText("No", { exact: true }),
    ).toBeVisible();
  } finally {
    if (child.exitCode === null) {
      child.kill("SIGTERM");
      await new Promise((resolve) => child.once("exit", resolve));
    }
    await rm(data, { recursive: true });
  }
});
