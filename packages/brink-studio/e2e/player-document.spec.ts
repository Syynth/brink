/**
 * Player document e2e (issue #120, spec §4, §5.4, §7.6, §7.8).
 *
 * Real-input flows over the player as an editor-area document: the fresh
 * load reproduces the Inky two-up (editor left, player right, editor
 * focused; the player tool window is gone and the Debugger panel holds the right
 * strip's start slot), the session plays inside the document (stop →
 * placeholder → Start → continue → choose), story.openPlayer focuses the
 * existing tab, group maximize via the palette hides docks/siblings and
 * Escape restores them, and Mod-\ duplicates the player tab into a second
 * live view of the one session.
 */

import { test, expect, type Locator, type Page } from "@playwright/test";
import { ensureStoryStarted } from "./session-helpers.js";

function group(page: Page, index: number): Locator {
  return page.locator(".shell-editor-group").nth(index);
}

function tabsIn(g: Locator): Locator {
  return g.locator(".brink-tab .brink-tab-label");
}

/** Run a palette command by title (real input: Mod-Shift-P, type, Enter). */
async function runPaletteCommand(page: Page, title: string): Promise<void> {
  await page.keyboard.press("ControlOrMeta+Shift+P");
  const input = page.locator(".shell-palette-input");
  await expect(input).toBeVisible();
  await input.fill(title);
  await page.keyboard.press("Enter");
}

/** Click Continue until the named choice is on offer, then pick it. */
async function continueToChoice(pane: Locator, choice: string): Promise<void> {
  const target = pane.locator(".choices button", { hasText: choice });
  const continueBtn = pane.locator(".choices button", { hasText: "Continue" });

  // The story also plays on by itself, so the choices can arrive while a
  // click on Continue is on its way, and take the button's place for good.
  // Without its own limit that click would wait until the test runs out
  // (#3220). A click too many does no harm here.
  await expect
    .poll(
      async () => {
        if ((await target.count()) > 0) return true;
        await continueBtn.first().click({ timeout: 1000 }).catch(() => {});
        return false;
      },
      { timeout: 30_000 },
    )
    .toBe(true);

  // Once, and with no limit of its own. The card takes most of a second to
  // turn over, and Playwright clicks when it is still. A click cut off after
  // it landed looks like a failed one, and trying again then looks for a
  // choice that has already been picked.
  await target.first().click();
}

test.describe("player document", () => {
  // The default (toppled-temple) project. Since W7/#3300 (RULED: no
  // auto-start) the startup compile leaves the Player idle — tests that
  // drive story CONTENT call ensureStoryStarted themselves; the layout
  // tests must NOT (clicking Start moves focus into the player group,
  // which would break the "editor focused" fresh-load pin).
  test.beforeEach(async ({ page }) => {
    await page.goto("/");
    await page.waitForSelector(".cm-content", { timeout: 10000 });
  });

  test("fresh load is the Inky two-up: editor left, player right, editor focused", async ({
    page,
  }) => {
    await expect(page.locator(".shell-editor-group")).toHaveCount(2);
    await expect(tabsIn(group(page, 0))).toHaveText(["main.ink"]);
    await expect(tabsIn(group(page, 1))).toHaveText(["Player"]);
    await expect(page.locator(".player-pane")).toBeVisible();
    // Typing goes to the editor: the left group is focused.
    await expect(group(page, 0)).toHaveAttribute("data-focused", "true");

    // The player tool window is gone — no strip icon anywhere — and State
    // View takes the right strip's start slot (still closed by default).
    await expect(page.locator('.shell-strip-btn[aria-label="Player"]')).toHaveCount(0);
    await expect(
      page.locator(
        '.shell-strip-right .shell-strip-section-start .shell-strip-btn[aria-label="Debugger"]',
      ),
    ).toBeVisible();
    await expect(page.locator('[data-toolwindow="state"]')).toHaveCount(0);
  });

  test("the session plays inside the document: stop, start, continue, choose", async ({
    page,
  }) => {
    await ensureStoryStarted(page);
    // Driving the story to a choice point takes longer than a simple UI test.
    test.slow();
    const pane = page.locator(".player-pane");
    // The startup compile auto-starts the session.
    await expect(pane.locator(".story-text")).toContainText("Toppled Temple", {
      timeout: 10000,
    });

    // Stop → the idle LAUNCHER (W14/#3307): Run-from-the-start plus the
    // two save sections replace the old placeholder.
    await runPaletteCommand(page, "Story: Stop");
    await expect(pane).toContainText("Run from the start");
    await expect(pane).toContainText("This computer");

    // Start from the launcher, then play to the first choice point.
    await pane.locator(".session-placeholder-start").click();
    await expect(pane.locator(".story-text")).toContainText("Toppled Temple");

    // Choose inside the document: drive to the merchant choice and pick it; the
    // choice echoes into the transcript.
    await continueToChoice(pane, "Browse his wares");
    await expect(pane.locator(".story-text")).toContainText("Browse his wares");
  });

  test("story.openPlayer focuses the existing tab instead of duplicating", async ({
    page,
  }) => {
    // Focus the editor group first.
    await group(page, 0).locator(".cm-content").click();
    await expect(group(page, 0)).toHaveAttribute("data-focused", "true");

    await runPaletteCommand(page, "Story: Open Player");

    await expect(group(page, 1)).toHaveAttribute("data-focused", "true");
    await expect(page.locator(".shell-editor-group")).toHaveCount(2);
    await expect(page.locator(".brink-tab-label", { hasText: "Player" })).toHaveCount(1);
  });

  test("group maximize hides docks and siblings; Escape restores them", async ({
    page,
  }) => {
    // Baseline: binder dock open, two groups.
    await expect(page.locator(".shell-dock-left")).toBeVisible();
    await expect(page.locator(".shell-editor-group")).toHaveCount(2);

    // Focus the player group (click its tab), then maximize via the palette.
    await page.locator(".brink-tab", { hasText: "Player" }).click();
    await runPaletteCommand(page, "Editor: Toggle Maximized Group");

    await expect(page.locator(".shell-editor-group")).toHaveCount(1);
    await expect(tabsIn(group(page, 0))).toHaveText(["Player"]);
    await expect(page.locator(".player-pane")).toBeVisible();
    await expect(page.locator(".shell-dock-left")).toHaveCount(0);

    // Escape restores the previous layout exactly: both groups, binder dock.
    await page.keyboard.press("Escape");
    await expect(page.locator(".shell-editor-group")).toHaveCount(2);
    await expect(tabsIn(group(page, 0))).toHaveText(["main.ink"]);
    await expect(page.locator(".shell-dock-left")).toBeVisible();
    await expect(page.locator('[data-toolwindow="binder"]')).toBeVisible();
  });

  test("the maximize button in the player header toggles its own group", async ({
    page,
  }) => {
    await page.locator(".player-pane .header button.player-btn-maximize").click();
    await expect(page.locator(".shell-editor-group")).toHaveCount(1);
    await expect(page.locator(".player-pane")).toBeVisible();

    await page.locator(".player-pane .header button.player-btn-maximize").click();
    await expect(page.locator(".shell-editor-group")).toHaveCount(2);
  });

  test("Mod-\\ duplicates the player tab: two live views of one session", async ({
    page,
  }) => {
    test.slow(); // drives the story to a choice
    await ensureStoryStarted(page);
    const pane = page.locator(".player-pane");
    await expect(pane.locator(".story-text")).toContainText("Toppled Temple", {
      timeout: 10000,
    });

    await page.locator(".brink-tab", { hasText: "Player" }).click();
    await page.keyboard.press("ControlOrMeta+\\");

    await expect(page.locator(".shell-editor-group")).toHaveCount(3);
    await expect(page.locator(".brink-tab-label", { hasText: "Player" })).toHaveCount(2);

    // Both views are plain subscribers over the one session: same content,
    // and driving the story from one updates the other.
    const panes = page.locator(".player-pane");
    await expect(panes).toHaveCount(2);
    await expect(panes.nth(0).locator(".story-text")).toContainText("Toppled Temple");
    await expect(panes.nth(1).locator(".story-text")).toContainText("Toppled Temple");

    await continueToChoice(panes.nth(1), "Push past him");
    await expect(panes.nth(0).locator(".story-text")).toContainText("Push past him");
  });
});
