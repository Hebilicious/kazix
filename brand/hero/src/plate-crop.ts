/** Native wide 21:9 key-art plate dimensions in pixels. */
export const art = { width: 2400, height: 1028, pad: 0 } as const;

/** Horizontal slice preserved for narrow viewports (<= 960px), keeping head, singularity, and blades framed with parallax margin. */
export const phoneCrop = { x: 420, width: 1560 } as const;

export const phoneMedia = "(max-width: 960px)";
