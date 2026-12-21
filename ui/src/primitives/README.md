# UI Primitives (`ui/src/primitives`)

Single import boundary for Media Shack's reusable design-system primitives:

- `Button` — standard action buttons
- `Slider` — unified `linear` / `piecewise` marker slider with presets and value readout
- `SwitchRow` — accessible toggle switch rows (`tile`, `row`, `card`)
- `SegmentedControl` — mutually exclusive option bars (`bar`, `grid`)
- `Select` — styled dropdowns
- `SearchInput` — search fields with clear control
- `Badge` — compact status/count badges
- `WorkspaceModeRail` — top-level workspace mode switcher

## Rule

Do not introduce new raw `<button>`, `<input type="range|checkbox|text|number">`, or `<select>` controls outside `ui/src/components/` and `ui/src/primitives/`. Enforce this with:

```bash
python3 scripts/check-ui-primitives.py
```

When migrating existing raw controls to primitives, lower the baseline counts with:

```bash
python3 scripts/check-ui-primitives.py --update-baseline
```
