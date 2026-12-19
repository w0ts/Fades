// SPDX-License-Identifier: GPL-3.0-only
// Visible Chrome for the JLC quote (the User watches it). Uses a Chrome profile already signed in to JLCPCB:
// JLC_PROFILE, by default the one of jank's scripts/jlcone (signed in there with its signin.mjs).
// KEEP=1 leaves the window open after the quote until the User closes it.
import { chromium } from "playwright";
import os from "node:os";
import path from "node:path";

export async function open() {
  const dir = process.env.JLC_PROFILE || path.join(os.homedir(), "GitHub", "jank", "scripts", "jlcone", "out", "chrome-profile");
  const ctx = await chromium.launchPersistentContext(dir, { channel: "chrome", headless: false, viewport: { width: 1400, height: 1000 } });
  const page = ctx.pages()[0] || (await ctx.newPage());
  return { page, close: () => process.env.KEEP ? new Promise((done) => { console.log("quote done: close the window when you have seen it"); ctx.on("close", done); }) : ctx.close() };
}
