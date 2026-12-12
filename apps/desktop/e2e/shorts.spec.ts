import AxeBuilder from "@axe-core/playwright";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page, type TestInfo } from "@playwright/test";

// STATE.md F9.2 against `vite --mode fixture`: "Make a short" from an
// item's details, the range editor on the real video, the Shorts screen
// with a clip being made and played. The encoder is tested in Rust
// (crates/vv-engine/tests/shorts.rs); the vvmedia `short/<id>` path in
// tests/media_protocol.rs.

/** A 12 s H.264 file (tests/fixtures/shorts): the matrix files are 3 s, shorter than any short. */
const SOURCE = readFileSync(join(import.meta.dirname, "../../../tests/fixtures/shorts/source-12s.mp4"));

/** Serves the 12 s file, with byte ranges, wherever the fixture plays its H.264 file. */
async function longSource(page: Page) {
  await page.route("**/fixture-media/mp4-h264-aac.mp4", (route) => {
    const m = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers()["range"] ?? "");
    if (!m) return route.fulfill({ status: 200, contentType: "video/mp4", headers: { "Accept-Ranges": "bytes" }, body: SOURCE });
    const start = Number(m[1]);
    const end = m[2] ? Math.min(Number(m[2]), SOURCE.length - 1) : SOURCE.length - 1;
    return route.fulfill({
      status: 206,
      contentType: "video/mp4",
      headers: { "Accept-Ranges": "bytes", "Content-Range": `bytes ${start}-${end}/${SOURCE.length}` },
      body: SOURCE.subarray(start, end + 1),
    });
  });
}

const shot = (page: Page, name: string, info: TestInfo) => page.screenshot({ path: `../../test-artifacts/screenshots/shorts-${name}-${info.project.name}.png` });

async function serious(page: Page, scope?: string) {
  const builder = new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"]);
  if (scope) builder.include(scope);
  const { violations } = await builder.analyze();
  return violations.filter((v) => v.impact === "critical" || v.impact === "serious").map((v) => `${v.id} (${v.impact}): ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(", ")}`);
}

test("makes a short from a video's details and plays it (SHO-01…03, 09)", async ({ page }, info) => {
  await longSource(page);
  await page.goto("/");
  await page.locator('[data-testid="library-card"][data-id$="0005"]').dblclick();
  await page.getByTestId("inspector").getByTestId("inspector-make-short").click();
  const editor = page.getByTestId("short-editor");
  await expect(editor).toBeVisible();
  const video = editor.getByTestId("short-video");
  // The real file's length bounds the range: a 12 s video.
  await expect(editor.getByTestId("short-end")).toHaveAttribute("data-ms", "12000");
  await video.evaluate((v: HTMLVideoElement) => (v.currentTime = 3));
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => v.currentTime)).toBeGreaterThan(2.9);
  await editor.getByTestId("short-set-start").click();
  await expect(editor.getByTestId("short-start")).toHaveText("0:03.0");
  await editor.getByTestId("short-end-earlier").click();
  await expect(editor.getByTestId("short-length")).toHaveText("Length: 0:08.5");
  await editor.getByTestId("short-preview").click();
  await expect.poll(() => video.evaluate((v: HTMLVideoElement) => !v.paused && v.currentTime >= 3)).toBe(true);
  await editor.getByTestId("short-framing").selectOption("manual");
  await expect(editor.getByTestId("short-position")).toBeVisible();
  expect(await serious(page, '[data-testid="short-editor"]')).toEqual([]);
  await shot(page, "editor", info);
  await editor.getByTestId("short-title").fill("Tatilden bir an");
  await editor.getByTestId("short-save-make").click();

  // Saving goes to the Shorts screen, where the clip is made.
  await expect(editor).toHaveCount(0);
  const row = page.getByTestId("short-row");
  await expect(row).toHaveCount(1);
  await expect(row.getByTestId("short-range")).toHaveText("0:03 – 0:11 (0:08)");
  await expect(row).toHaveAttribute("data-status", "ready", { timeout: 10_000 });
  expect(await serious(page)).toEqual([]);
  await shot(page, "list", info);
  await row.getByTestId("short-play").click();
  const played = page.getByTestId("short-player-video");
  await expect.poll(() => played.evaluate((v: HTMLVideoElement) => v.videoWidth)).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("short-player")).toHaveCount(0);
});

test("the Shorts screen is in the menu and explains how to start", async ({ page }, info) => {
  await page.goto("/");
  await expect(page.getByTestId("library-card").first()).toBeVisible();
  if (info.project.name === "narrow-800") await page.getByTestId("menu-button").click();
  await page.getByTestId("nav-shorts").click();
  await expect(page.getByTestId("shorts-empty")).toBeVisible();
  await expect(page.getByTestId("shorts-legal")).toBeVisible();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(/Shorts/);
  expect(await serious(page)).toEqual([]);
});

test("a video shorter than a short can't be cut (SHO-02)", async ({ page }) => {
  await page.goto("/");
  await page.locator('[data-testid="library-card"][data-id$="0005"]').dblclick();
  await page.getByTestId("inspector").getByTestId("inspector-make-short").click();
  const editor = page.getByTestId("short-editor");
  // The 3 s matrix file: its real length wins over the stored 12 s.
  await expect(editor.getByTestId("short-end")).toHaveAttribute("data-ms", "3000");
  await expect(editor.getByTestId("short-range-problem")).toContainText("at least 0:05");
  await expect(editor.getByTestId("short-save-make")).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(editor).toHaveCount(0);
});

test("cuts a short on transcript lines with corrected captions (SHO-04, SHO-08)", async ({ page }, info) => {
  await longSource(page);
  await page.goto("/");
  await page.locator('[data-testid="library-card"][data-id$="0005"]').dblclick();
  const inspector = page.getByTestId("inspector");
  // A local transcript first (fixture: three Turkish lines in 9.5 s).
  await inspector.getByTestId("transcribe-start").click();
  await expect(inspector.getByTestId("transcript-row").first()).toBeVisible({ timeout: 10_000 });
  await inspector.getByTestId("inspector-make-short").click();
  const editor = page.getByTestId("short-editor");
  const lines = editor.getByTestId("short-line");
  await expect(lines).toHaveCount(3);
  await lines.nth(0).getByTestId("short-line-start").click();
  await lines.nth(1).getByTestId("short-line-end").click();
  await expect(editor.getByTestId("short-length")).toHaveText("Length: 0:06.1");
  await editor.getByTestId("short-captions-on").check();
  await editor.getByTestId("short-captions-style").selectOption("box");
  const text = editor.getByTestId("short-caption-text");
  await expect(text).toHaveCount(2);
  await text.first().fill("Günaydın İzmir!");
  await lines.nth(0).getByTestId("short-line-seek").click();
  await expect(editor.getByTestId("short-caption-preview")).toHaveText("Günaydın İzmir!");
  expect(await serious(page, '[data-testid="short-editor"]')).toEqual([]);
  await shot(page, "captions", info);
  await editor.getByTestId("short-save-make").click();
  const row = page.getByTestId("short-row");
  await expect(row.getByTestId("short-has-captions")).toBeVisible();
  await expect(row).toHaveAttribute("data-status", "ready", { timeout: 10_000 });
});

test("AI highlights: set the Shorts API, get a moment, make it a draft (SHO-11, AI-D02)", async ({ page }, info) => {
  await longSource(page);
  await page.goto("/");
  await expect(page.getByTestId("library-card").first()).toBeVisible();
  // Settings → Shorts AI: another computer is asked about first.
  await page.keyboard.press("Control+,");
  const settings = page.getByTestId("settings");
  const block = settings.getByTestId("highlight-api");
  await block.getByTestId("highlight-api-model").fill("google/gemini-2.5-flash");
  await block.getByTestId("highlight-api-key").fill("sk-or-test");
  await block.getByTestId("highlight-api-save").click();
  const consent = page.getByTestId("confirm-dialog");
  await expect(consent.getByTestId("highlight-remote")).toContainText("Never sent");
  expect(await serious(page, '[data-testid="confirm-dialog"]')).toEqual([]);
  await consent.getByRole("button", { name: "Allow and check" }).click();
  await expect(block.getByTestId("highlight-api-summary")).toContainText("google/gemini-2.5-flash");
  await shot(page, "highlight-settings", info);
  await block.getByTestId("highlight-api-edit").focus();
  await page.keyboard.press("Escape");
  await expect(settings).toBeHidden();

  await page.locator('[data-testid="library-card"][data-id$="0005"]').dblclick();
  const inspector = page.getByTestId("inspector");
  const box = inspector.getByTestId("inspector-highlights");
  await expect(box.getByTestId("highlights-no-transcript")).toBeVisible();
  await inspector.getByTestId("transcribe-start").click();
  await expect(inspector.getByTestId("transcript-row").first()).toBeVisible({ timeout: 10_000 });
  // The section sees the new transcript by itself.
  await box.getByTestId("highlights-ask").click({ timeout: 10_000 });
  const moment = box.getByTestId("highlight");
  await expect(moment).toHaveCount(1, { timeout: 10_000 });
  await expect(moment.getByTestId("highlight-quote")).toContainText("Günaydın");
  await expect(box.getByTestId("highlights-run")).toContainText("characters sent to google/gemini-2.5-flash");
  expect(await serious(page, '[data-testid="inspector-highlights"]')).toEqual([]);
  await shot(page, "highlights", info);
  await moment.getByTestId("highlight-accept").click();
  await box.getByTestId("highlight-open-shorts").click();
  const row = page.getByTestId("short-row");
  await expect(row).toHaveCount(1);
  await expect(row).toHaveAttribute("data-status", "draft");
  await expect(row.getByTestId("short-has-captions")).toBeVisible();
});
