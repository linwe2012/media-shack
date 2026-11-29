export const MODES = {
  explore: {
    label: "Explore",
    fullLabel: "Explore & Triage",
    desc: "Sort largest first, preview scenes, protect important videos, and tag the rest.",
    iconPath: "m21 21-5.197-5.197m0 0A7.5 7.5 0 1 0 5.196 5.196a7.5 7.5 0 0 0 10.607 10.607Z",
  },
  encode: {
    label: "Transcode",
    fullLabel: "Videos to Transcode",
    desc: "Filter & configure videos, then add selected files to the Encode Queue.",
    iconPath: "M3.75 13.5l10.5-11.25L12 10.5h8.25L9.75 21.75 12 13.5H3.75z",
  },
  organize: {
    label: "Organize",
    fullLabel: "Organize Collection",
    desc: "Largest files, exact & similar duplicates (SQLite cache), watermark & face tags, sort into folders.",
    iconPath: "M3.75 9.776c.112-.017.227-.026.344-.026h15.812c.117 0 .232.009.344.026m-16.5 0a2.25 2.25 0 0 0-1.883 2.542l.857 6a2.25 2.25 0 0 0 2.227 1.932H19.05a2.25 2.25 0 0 0 2.227-1.932l.857-6a2.25 2.25 0 0 0-1.883-2.542m-16.5 0V6A2.25 2.25 0 0 1 6 3.75h3.879a1.5 1.5 0 0 1 1.06.44l2.122 2.12a1.5 1.5 0 0 0 1.06.44H18A2.25 2.25 0 0 1 20.25 9v.776",
  },
  repair: {
    label: "Repair",
    fullLabel: "Repair Videos",
    desc: "Diagnose atoms & recover unseekable or truncated MP4/MOV clips non-destructively.",
    iconPath: "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z",
  },
};

export type WorkspaceMode = keyof typeof MODES;
export const WORKSPACE_MODES = Object.keys(MODES).filter(isWorkspaceMode);

export function isWorkspaceMode(value: string): value is WorkspaceMode {
  return Object.hasOwn(MODES, value);
}
