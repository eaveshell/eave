# Battery: time in the bar, the horizon in the popover — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The battery item shows the time left inside a borderless capsule filled to the charge, and its popover leads with that time and a chart of the last hour and the hours ahead that the hand can scrub.

**Architecture:** ebb gains one read-only query, the charge over a recent span, from rows it already records. eave-api gains three primitives (`span`, `capsule`, `forecast`) that carry only numbers; the host draws them (new `span.rs`, `capsule.rs`, `forecast.rs` next to `icon.rs` and `meter.rs`) and handles the scrub itself, so dragging sends no messages. The battery plugin describes the bar item and the popover with them.

**Tech Stack:** Rust 2024, iced 0.14 canvas, eave-api, ebb 0.3 (SQLite via rusqlite).

**Spec:** the mockups at https://claude.ai/artifact/4CFFyEeXFnrsJg1Myq7NAG — icon variant **D** ("Il tempo nella capsula") and panel **B** ("L'orizzonte"), with its reworked header. Decisions taken in the conversation are under *Decisions* below; where the mockup and this plan differ, the plan wins.

## Decisions

- **Bar:** a capsule with no outline, its fill the charge, the time left inside: digits bold, units (`h`, `m`) smaller and lighter, never a colon: `1h33`, `42m`, `12h` (10 h and over: hours only). Where the fill's edge crosses the text, the text is dark on the fill and light on the empty part. Charging: the fill is `Tone::Good`, its edge ripples and gulps like today's battery, a bolt sits after the capsule, and the time counts to the charge limit (or full). No time to give (full, held at the limit, unknown, 0 minutes, beyond ebb's horizon): the capsule shows the percentage (`39%`). Hovering shows the percentage.
- **Popover header:** left, `display(span(minutes))` in the battery's tone, under it a dim line `until empty, around 15:46` (charging: `until 80%, around 15:24`, or `until full, …`). Right, the percentage, under it the power, dim (`40.2 W`; charging `38.0 W in`). With no time to give, today's counter and state text.
- **Chart (replaces the meter):** x from 60 min ago to 150 min ahead; y 0–100 %. The past: a solid line in the tone, filled faintly under it, broken where samples are more than 3 min apart. "Now": a hairline and a dot. Ahead: a fan from now to where ebb's low, median and high estimates reach the target (0 %, or the limit while charging), the median dashed; charging, it rises to the limit then stays flat. The fan's foot on the 0 % line is lit from low to high: that *is* the range, so the header has no "likely …" line. Hour labels under the axis, and "now".
- **Scrub:** press or drag on the chart: a column of light at that minute, a dot on the line, and a small readout drawn by the host above it: `15:20 · 16%` and, ahead and discharging, `9–21%`; in the past, `14:02 · 48%`. Release: the beam fades. The popover header does not change while scrubbing (the host can't change plugin nodes); this differs from the mockup.
- **History comes from ebb's recording** (`samples` table: `wall_s`, `percent`, `external_power`), read on the thread the popover already uses, only while the popover is open. No eave-side ring buffer. Without an ebb recording the chart has no past.
- **Out of scope (later, if wanted):** "without this program" lines on hovering an app row, the Health shell, the activity progress bar, counting the bar's time through the minutes in between.

## Global Constraints

- No new dependency in eave or ebb. Local time in the plugin comes from `ebb::localtime::local(wall_s)`, already a dependency.
- No new colors: only `Tone`s and the palette's ink, track (`TRACK`, 14 %) and island background. The dark ink on the capsule's fill is the island background color (`Palette::of(theme).island_bg`), as `icon.rs` does, so the light scheme and glass mirror it.
- Motion reuses existing constants: the capsule's pour reuses `icon.rs`'s `Pour`/`liquid` and `BATTERY_GULP*`/`BATTERY_FRAME`; the beam's fade uses an existing fade constant (`ALTERNATE_FADE`). New constants only for sizes, each with a comment saying what it is.
- Nothing draws at rest: the capsule caches its still drawing like `icon.rs`'s `Glyph`; the chart redraws only while scrubbing or fading.
- Plugins describe, the host draws: the plugin passes minutes, fractions and points, never strings for the readouts the host formats, never colors or sizes.
- Both aarch64 and x86_64 build. `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass in both repos.
- Measure RSS, idle CPU and binary size before Task 4 and after Task 7 ([docs/development.md#measuring](../../development.md#measuring)); record the numbers in the D-140/D-141 entries.
- Versions: eave-api 0.1.11 → 0.1.12 (additive), ebb 0.3.0 → 0.3.1 (additive). Publishing and tags wait for the user.

## Review Focus

1. **No time to give** (status Full, Not charging at the limit, Unknown, an estimate of 0 min, `beyond` two days): the capsule shows the percentage and the chart draws no fan, only past and now. → Task 4 and Task 6 tests.
2. **The fan runs off the chart** (median or high past 150 min, e.g. 3 h left at 80 %): lines are clipped at the right edge, the foot's lit range is clipped too, and a scrub at the edge still reads a value. → Task 5 `expected_at` tests at 150 min.
3. **Gaps in the past** (suspend, collector stopped): the past line breaks instead of drawing a straight line across; an empty history draws no past at all. → Task 5 `runs` tests, Task 7 `thin` test.
4. **Midnight:** hour labels and readouts wrap (`23:32` now → `0:00`, `1:00` ahead). → Task 5 `hours` test.
5. **Light scheme and glass:** the capsule's dark-on-fill text is the island background, not black, so in the light scheme it is white on a dark fill. → Task 3 test on the ink choice.

---

## Part 1 — ebb (`~/code/ebb`, branch `history`, worktree per its own conventions)

ebb's AGENTS.md asks for an approved plan before code: this part is that plan.

### Task 1: The charge over a recent span

**Files:**
- Modify: `crates/ebb-store/src/lib.rs` (new `ChargePoint`, `Store::charge_points`)
- Modify: `crates/ebb/src/local.rs` (`Local::history`), `crates/ebb/src/lib.rs` (re-export `ChargePoint`)
- Test: `crates/ebb/tests/store.rs`, `crates/ebb/tests/local.rs`
- Modify: `AGENTS.md` (the `ebb` crate's list of reads gains `history(since_wall_s)`)

**Interfaces:**
- Produces:
  - `ebb_store::ChargePoint { pub wall_s: f64, pub percent: f64, pub plugged: Option<bool> }`, `#[derive(Clone, Debug, PartialEq, serde::Serialize)]`
  - `Store::charge_points(&self, since_wall_s: f64) -> Result<Vec<ChargePoint>>`: samples with a battery and a percent, `wall_s >= since_wall_s`, oldest first. Reads only `samples` (no child tables). Walks `ORDER BY id DESC` and stops at the first row older than `since_wall_s`, then reverses, so it never scans the whole table (there is no index on `wall_s`; ids rise with time).
  - `Local::history(&self, since_wall_s: f64) -> Result<Vec<ChargePoint>, Error>`: opens the store read-only and calls the above; `Ok(vec![])` when nothing is recorded.
  - `pub use ebb_store::ChargePoint;` from the `ebb` crate.

- [ ] **Step 1: Write the failing tests**

In `tests/store.rs`, `charge_points_are_the_recent_samples_in_order`: record 20 snapshots of the fake machine through the collector into a temp store (as the file's other round-trip tests do), then with `cut` = the 11th sample's `wall_s`:
```rust
let points = store.charge_points(cut).unwrap();
assert_eq!(points.len(), 10);
assert!(points.windows(2).all(|w| w[0].wall_s < w[1].wall_s));
assert_eq!(points[0].wall_s, cut);
assert!(points.iter().all(|p| (0.0..=100.0).contains(&p.percent)));
assert_eq!(store.charge_points(f64::INFINITY).unwrap(), vec![]);
```
In `tests/local.rs`, `history_reads_the_recording_and_writes_nothing`: on `copy_of_golden("history")`, take the last sample's `wall_s` as `end`, `Local::at(db).history(end - 3600.0)`: non-empty, all `wall_s >= end - 3600.0`, last `wall_s == end`; the file's modification time is unchanged (as `forecast_from_a_recording_writes_nothing` checks). And `Local::at(missing_path).history(0.0)` is `Ok(vec![])`.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p ebb-battery --test store charge_points && cargo test -p ebb-battery --test local history`
Expected: compile errors, `charge_points` / `history` not found.

- [ ] **Step 3: Implement `ChargePoint`, `Store::charge_points`, `Local::history`** as in Interfaces. `plugged` is the `external_power` column (`NULL` → `None`).

- [ ] **Step 4: Run the whole suite**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: all pass, golden fixtures untouched.

- [ ] **Step 5: Commit**

```bash
git add crates/ebb-store/src/lib.rs crates/ebb/src/local.rs crates/ebb/src/lib.rs crates/ebb/tests/store.rs crates/ebb/tests/local.rs AGENTS.md
git commit -m "feat(ebb): history, the charge over a recent span"
```

- [ ] **Step 6: Bump to 0.3.1 (commit only)**

Bump `[workspace.package] version` and the four `[workspace.dependencies]` versions to `0.3.1`; `cargo test --workspace`; commit `chore: release 0.3.1`. **Stop: merging, publishing and tagging wait for the user.** Task 7 needs 0.3.1 on crates.io.

---

## Part 2 — eave (worktree `.worktrees/battery-horizon`, branch `battery-horizon`)

### Task 2: `ui::span`, a stretch of time

**Files:**
- Modify: `crates/eave-api/src/ui.rs` (new `Kind::Span`, `pub fn span`, tone handling in `set_tone`)
- Create: `crates/eave/src/span.rs`; Modify: `crates/eave/src/kit.rs` (render arm; every exhaustive `match` over `Kind` — the compiler lists them, also in `shortcut.rs`), `crates/eave/src/main.rs` or `lib.rs` (module), `crates/eave/src/theme.rs`
- Modify: `docs/plugins.md` (the vocabulary paragraph: `span(minutes)` after `counter`)

**Interfaces:**
- Produces:
  - `pub fn span<M>(minutes: u32) -> Node<M>`; `Kind::Span { minutes: u32, tone: Option<Tone> }`. Doc: "A stretch of time, as the host writes one: digits with smaller, lighter units and never a colon, so it doesn't read as a clock: `1h33`, `42m`, `12h`."
  - In the host, `pub(crate) fn parts(minutes: u32) -> Vec<(String, bool)>` (`bool` = is a unit), used by Task 3 too.
  - `theme::SPAN_UNIT_SCALE: f32 = 0.76` (a unit's size against its digits).

- [ ] **Step 1: Failing test** in `span.rs`:
```rust
#[test]
fn writes_hours_and_minutes_without_a_colon() {
    let text = |m| parts(m).into_iter().map(|(s, _)| s).collect::<String>();
    assert_eq!(text(0), "0m");
    assert_eq!(text(42), "42m");
    assert_eq!(text(60), "1h00");
    assert_eq!(text(93), "1h33");
    assert_eq!(text(599), "9h59");
    assert_eq!(text(600), "10h");
    assert_eq!(text(749), "12h");
    assert_eq!(parts(93), vec![("1".into(), false), ("h".into(), true), ("33".into(), false)]);
}
```
- [ ] **Step 2:** `cargo test -p eave span::` → fails (no `parts`).
- [ ] **Step 3: Implement** `parts`, and the widget: like `counter.rs` (paragraphs measured, drawn on one baseline), digits in the context's text size and weight (`display` makes it large, as for `counter`), units at `SPAN_UNIT_SCALE` and in `Tone::Dim`'s color of the same ink. `ui::span` and its render arm in `kit.rs`.
- [ ] **Step 4:** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` → pass.
- [ ] **Step 5: Commit** `feat(api): span, a stretch of time written without a colon`.

### Task 3: `ui::capsule`, the charge with something inside

**Files:**
- Modify: `crates/eave-api/src/ui.rs` (`pub enum Readout`, `Kind::Capsule`, `pub fn capsule`, `Node::charging`)
- Create: `crates/eave/src/capsule.rs`; Modify: `crates/eave/src/icon.rs` (make `Pour`, `Gulp`, `liquid` `pub(crate)`; no behaviour change), `kit.rs`, `theme.rs`
- Modify: `docs/plugins.md` (vocabulary: `capsule(fraction, readout)` with `.charging(bool)`)

**Interfaces:**
- Consumes: `span::parts` (Task 2).
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Readout { Percent(u8), Span(u32) }` (minutes).
  - `pub fn capsule<M>(fraction: f32, readout: Readout) -> Node<M>`; `Kind::Capsule { fraction: f32, readout: Readout, charging: bool, tone: Option<Tone> }`; `Node::charging(self, bool) -> Self` (no-op on other kinds, like `limit`). Doc: "A capsule with no outline, filled to `fraction` in its tone, with `readout` inside; the text is dark where the fill is under it and light where it isn't. `.charging(true)` ripples its edge and gulps, with a bolt after it."
  - Host: `pub(crate) fn inks(fill: Color, island: Color, ink: Color) -> (Color /*on the fill*/, Color /*on the track*/)` returning `(island, ink)`; pure, so the light scheme is testable.
  - `theme::CAPSULE_HEIGHT = 14.0`, `CAPSULE_TEXT = 10.5` (digits' size), `CAPSULE_PAD = 5.5` (text to each end), `CAPSULE_UNIT_ALPHA = 0.6` (units' opacity on either ink). Corner: half the height.

- [ ] **Step 1: Failing tests** in `capsule.rs`: `text_on_the_fill_takes_the_island_color` — `inks(white, black, white) == (black, white)` and, light scheme, `inks(black, white, black) == (white, black)`; and `the_width_follows_the_readout` — `width(Readout::Span(93)) > width(Readout::Span(42))` and `width(Readout::Percent(100)) > width(Readout::Percent(9))`, with `fn width(readout: Readout) -> f32` measuring text at `CAPSULE_TEXT` plus `2 * CAPSULE_PAD`.
- [ ] **Step 2:** `cargo test -p eave capsule::` → fails.
- [ ] **Step 3: Implement** a canvas program modelled on `icon.rs`'s `Glyph`: same still `canvas::Cache` and `squish` handling, the same `Pour` stepping at `BATTERY_FRAME` while charging. Draw: track (ink at `TRACK` alpha) clipped to the capsule; fill (`liquid` while charging, a plain rectangle otherwise) in the tone; the text twice with `frame.with_clip` — left of the fill's edge in the on-fill ink, right of it in the on-track ink (the edge for clipping is the still level; the ripple is too small to matter). Text: `Readout::Span` via `span::parts`, `Readout::Percent(p)` as `p` then unit `%`; units at `SPAN_UNIT_SCALE` and `CAPSULE_UNIT_ALPHA`. In `kit.rs`, charging renders `row![capsule, icon(Icon::Bolt)]` with the icon in the same tone and spacing as other icon+text items.
- [ ] **Step 4:** tests + clippy pass.
- [ ] **Step 5: Commit** `feat(api): capsule, the charge with the time or percentage inside`.

### Task 4: The bar item shows the time

**Files:**
- Modify: `plugins/battery/src/lib.rs` (`item`, its tests, module docs), `crates/eave-api/Cargo.toml` (0.1.12 — commit only)
- Modify: `docs/design.md` (Components: a *Capsule* row; Palette/Motion where the battery is mentioned), `docs/decisions.md` (D-140), `docs/roadmap.md` if it lists the battery icon

**Interfaces:**
- Consumes: `ui::capsule`, `ui::Readout` (Task 3).
- Produces: `Battery::readout(&self) -> ui::Readout` (Task 6 uses it for the header).

- [ ] **Step 1: Measure the baseline** per development.md#measuring (RSS, idle CPU, binary size) and keep the numbers.
- [ ] **Step 2: Failing tests** in `lib.rs` (replace `shows_the_percentage_on_hover` and `the_percentage_gulps_while_charging`; `battery(..)` helper gains `time_to_empty`/`time_to_full` seconds):
  - `shows_the_time_left`: discharging 42 %, `time_to_empty: 93 * 60` → `readout() == Readout::Span(93)`; the item is an `Alternate` whose option 0 is `Kind::Capsule { readout: Readout::Span(93), charging: false, .. }` and hovered option 1 is a capsule with `Readout::Percent(42)`.
  - `charging_counts_to_the_limit`: charging, `time_to_full: 52 * 60` → `Readout::Span(52)`, capsule `charging: true`.
  - `no_time_shows_the_percentage`: for each of `State::Full`, `State::NotCharging`, `State::Unknown`, and discharging with `time_to_empty: 0` → `Readout::Percent(42)`.
- [ ] **Step 3:** `cargo test -p eave-battery` → fails.
- [ ] **Step 4: Implement** `readout()` from `self.left()` (seconds → minutes, rounded; `Some(0)`/`None` → percent; only while `Charging` or `Discharging`), and `item()` as `ui::hover(capsule(time), capsule(percent))` with `.charging(self.charging())`, `.tone(self.tone())`. Drop the `gulp(label)`. Update the module doc's first paragraph.
- [ ] **Step 5:** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` → pass.
- [ ] **Step 6: Docs.** D-140 "The battery says the time left": why time over percent (what you act on), why units and no colon (never read as the clock beside it), why a capsule without outline (the shape says battery; split ink keeps 1 % readable), what falls back to percent; alternatives A/B/C/E/F from the mockups with one line each on why not; the measurements. design.md: *Capsule* row in Components; mention it under Gulp in Motion.
- [ ] **Step 7: Commit** `feat(battery): the time left in a capsule (D-140)`.
- [ ] **Step 8: Start the bar from this worktree** (`cargo run --release`) and ask the user to look at it at a few charges, charging and not, light and glass.

### Task 5: `ui::forecast`, the charge over time

**Files:**
- Modify: `crates/eave-api/src/ui.rs` (`pub struct Ahead`, `Kind::Forecast`, `pub fn forecast`, `Node::past`, `Node::ahead`)
- Create: `crates/eave/src/forecast.rs`; Modify: `kit.rs`, `theme.rs`, `docs/plugins.md`

**Interfaces:**
- Consumes: nothing from earlier tasks (readouts are clock times and percents).
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq)] pub struct Ahead { pub to: f32, pub median: u32, pub low: u32, pub high: u32 }` — the charge it heads for (0.0, or the limit as a fraction while charging) and minutes until it gets there.
  - `pub fn forecast<M>(charge: f32, clock: u16) -> Node<M>` (`clock`: minutes since local midnight, now); `Node::past(self, points: impl IntoIterator<Item = (f32, f32)>) -> Self` (minutes ago ≥ 0, charge 0–1, oldest first); `Node::ahead(self, Ahead) -> Self`. `Kind::Forecast { charge, clock, past: Vec<(f32, f32)>, ahead: Option<Ahead>, tone: Option<Tone> }`.
  - Host pure helpers, each tested:
    - `fn expected_at(charge: f32, ahead: &Ahead, minutes: f32) -> (f32, f32, f32)` — (median, early, late) charge at `minutes` ahead along straight lines from `charge` to `ahead.to` reached at `median`/`low`/`high`, held at `to` after. While discharging "early" is the `low` line (lower charge); while charging (`to > charge`) it is still the `low` line (higher charge). Order the returned pair `(min, max)` for the readout.
    - `fn runs(past: &[(f32, f32)]) -> Vec<&[(f32, f32)]>` — splits where consecutive points are more than `theme::FORECAST_GAP` (3.0 min) apart.
    - `fn hours(clock: u16) -> Vec<(f32, String)>` — every whole hour within `[-FORECAST_PAST, FORECAST_AHEAD]` of now, as (minutes from now, `"15:00"`), wrapping at midnight.
    - `fn clock_text(clock: u16, minutes: f32) -> String` — `"15:20"`, wrapping.
  - `theme::FORECAST_PAST = 60.0`, `FORECAST_AHEAD = 150.0`, `FORECAST_HEIGHT = 150.0`, `FORECAST_GAP = 3.0`.

- [ ] **Step 1: Failing tests** in `forecast.rs`:
```rust
#[test]
fn the_fan_runs_straight_to_the_target() {
    let empty = Ahead { to: 0.0, median: 93, low: 74, high: 118 };
    let (m, a, b) = expected_at(0.39, &empty, 46.5);
    assert!((m - 0.195).abs() < 1e-3);
    assert!((a - 0.39 * (1.0 - 46.5 / 74.0)).abs() < 1e-3);
    assert!((b - 0.39 * (1.0 - 46.5 / 118.0)).abs() < 1e-3);
    assert_eq!(expected_at(0.39, &empty, 150.0), (0.0, 0.0, 0.0));
    let charging = Ahead { to: 0.8, median: 52, low: 45, high: 60 };
    assert!((expected_at(0.39, &charging, 26.0).0 - 0.595).abs() < 1e-3);
    assert_eq!(expected_at(0.39, &charging, 150.0).0, 0.8);
}
#[test]
fn a_gap_breaks_the_past() {
    let past = [(60.0, 0.6), (59.0, 0.6), (40.0, 0.5), (39.0, 0.49)];
    assert_eq!(runs(&past).len(), 2);
    assert!(runs(&[]).is_empty());
}
#[test]
fn hours_wrap_at_midnight() {
    let labels: Vec<_> = hours(23 * 60 + 32).into_iter().map(|(_, t)| t).collect();
    assert_eq!(labels, ["23:00", "0:00", "1:00"]);
    assert_eq!(hours(14 * 60 + 32)[0], (-32.0, "14:00".into()));
    assert_eq!(clock_text(23 * 60 + 50, 20.0), "0:10");
}
```
- [ ] **Step 2:** `cargo test -p eave forecast::` → fails.
- [ ] **Step 3: Implement the helpers**, then the widget: a canvas program, `Length::Fill` wide, `FORECAST_HEIGHT` tall. Draw in this order: faint dashed grid at 50 % and 100 % with dim labels; the 0 % axis at `TRACK`; the past (each run a line in the tone, 2 px, with a fill under it from the tone at low alpha to none); the fan (the triangle now → (low, to) → (high, to), filled in the tone at `TRACK` alpha, clipped right of now; charging, the band between the low and high lines); the median dashed; the foot (discharging: a 2 px segment on the axis from low to high, in the tone, with 8 px ticks at each end that is on the chart); the now hairline and dot; hour labels and "now" under the axis, skipping labels within 26 px of now. Scrub state: `Option<f32>` minutes, set on press and drag (`mouse::Cursor` / touch, clamped to `[-oldest past, FORECAST_AHEAD]`), cleared on release; while set, a column of light at that x (three nested rectangles, 40/24/8 px wide, ink at 6/8/14 % alpha), a dot on the line (past value, or median ahead) and the readout text above the beam: `"{clock} · {p}%"` and, ahead while discharging, `"{a}–{b}%"` dim; kept inside the chart's width. After release the beam fades over `ALTERNATE_FADE`, requesting frames only until then.
- [ ] **Step 4:** tests + clippy pass.
- [ ] **Step 5: Commit** `feat(api): forecast, the charge over the last hour and the hours ahead`.

### Task 6: The popover leads with the time, over the chart

**Files:**
- Modify: `plugins/battery/src/lib.rs` (`popover`, `outlook` → `hero`, tests)

**Interfaces:**
- Consumes: `ui::span` (Task 2), `Battery::readout` (Task 4), `ui::forecast`, `ui::Ahead` (Task 5), `ebb::localtime::local`.
- Produces: `fn ahead(&self) -> Option<ui::Ahead>`; `fn clock_now() -> u16` (local minutes since midnight via `ebb::localtime::local(now)`). Task 7 adds `.past(..)` to the same node.

- [ ] **Step 1: Failing tests:**
  - `ahead_follows_ebbs_range`: discharging 39 % with a forecast whose estimate is median 93, low 74, high 118 min (seconds in `Estimate`) → `ahead() == Some(Ahead { to: 0.0, median: 93, low: 74, high: 118 })`.
  - `ahead_heads_for_the_limit`: charging, `charge_limit: Some(80)`, estimate median 52 → `to == 0.8`; with no limit → `to == 1.0`.
  - `ahead_without_ebb_is_the_kernels`: no forecast, discharging, `time_to_empty: 93 * 60` → `Some(Ahead { to: 0.0, median: 93, low: 93, high: 93 })`.
  - `no_fan_without_a_time`: Full and NotCharging → `None`.
- [ ] **Step 2:** `cargo test -p eave-battery` → fails.
- [ ] **Step 3: Implement.** `ahead()` from ebb's estimate when its method gives a range (`Habits`), else low = high = median, else the kernel's `left()`; `None` without a time. Header per *Decisions*: `row([column([display(span(m)).tone(t), label(sub).tone(Dim)]), fill(), column([label("39%"), label(power).tone(Dim)])])` when `readout()` is a `Span`; today's `display(counter(..))` and state text otherwise. The "around 15:46" clock comes from `clock_now()` plus the minutes. Replace the meter with `ui::forecast(fraction, clock_now()).tone(t)` plus `.ahead(a)` when there is one. Drop the "likely …" line; keep the `now(activity)` row and the tabs.
- [ ] **Step 4:** tests + clippy pass.
- [ ] **Step 5: Commit** `feat(battery): the popover leads with the time, over the horizon`.
- [ ] **Step 6:** Start the bar from this worktree and ask the user to try the popover: discharging, charging, held at the limit, a drag across now.

### Task 7: The last hour, from ebb (after ebb 0.3.1 is on crates.io)

**Files:**
- Create: `plugins/battery/src/history.rs`
- Modify: `plugins/battery/src/lib.rs` (`Message::History`, field `past: Vec<(f32, f32)>`, subscription, popover), `plugins/battery/Cargo.toml` (`ebb = { package = "ebb-battery", version = "0.3.1" }`, same for `ebb-core`, `ebb-platform`)
- Modify: `docs/decisions.md` (D-141), `docs/design.md` (Components: a *Forecast* row; Motion: the beam under Press/drag or its own row)

**Interfaces:**
- Consumes: `ebb::Local::history`, `ebb::ChargePoint` (Task 1); `Node::past` (Task 5).
- Produces: `history::watch() -> impl Stream<Item = Vec<(f32, f32)>>` — a thread named `eave-battery-history`, like `apps::watch`: reads `Local::open().history(now - 3600)` at once and every 60 s while the stream is held, calls `learned::trim()` after each read, sends `thin(&points, now)`. `pub fn thin(points: &[ebb::ChargePoint], now: f64) -> Vec<(f32, f32)>` — at most one point per minute (the last in each minute), as (minutes ago, percent / 100), oldest first.

- [ ] **Step 1: Failing test** in `history.rs`: `thins_to_a_point_a_minute` — 600 points 5 s apart, the last at `now` (so 49 min 55 s of them), percent falling linearly from 50 to 40 → 50 results (one per minute), the first ≈ (49.9, 0.5), the last == (0.0, 0.40), strictly decreasing minutes ago; and `thin(&[], now)` is empty; and a 20-minute hole in the input leaves a 20-minute step in the output (so `runs` breaks it).
- [ ] **Step 2:** `cargo test -p eave-battery history::` → fails.
- [ ] **Step 3: Implement** `thin`, `watch`; subscribe to it only while `self.open && self.reading.forecast.is_some()` (next to `apps::watch`); clear `past` on `Closed`; pass `.past(self.past.clone())` to the forecast.
- [ ] **Step 4:** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` → pass.
- [ ] **Step 5: Measure** RSS (popover closed, and open for two minutes), idle CPU, binary size against Task 4's baseline.
- [ ] **Step 6: Docs.** D-141 "The battery popover shows the charge over time": history from ebb's recording rather than an in-memory ring (it's already recorded, survives restarts, costs one short query a minute while open); the fan as straight lines to ebb's quantile times (ebb gives times, not trajectories; good enough to read and honest about its range); the scrub in the host (no messages, nothing at rest); the measurements. design.md rows.
- [ ] **Step 7: Commit** `feat(battery): the last hour from ebb's recording (D-141)`.
- [ ] **Step 8:** Start the bar from this worktree; ask the user to try it after a suspend too (the line should break).
