<script lang="ts">
  interface Props {
    size?: number;
  }
  let { size = 24 }: Props = $props();
</script>

<svg
  class="brand-shack-svg"
  xmlns="http://www.w3.org/2000/svg"
  viewBox="64 68 384 374"
  width={size}
  height={size}
  aria-hidden="true"
>
  <defs>
    <linearGradient id="ms-brand-body" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="var(--ms-icon-body-top, #2F3A35)" />
      <stop offset="100%" stop-color="var(--ms-icon-body-bot, #1B221F)" />
    </linearGradient>
    <linearGradient id="ms-brand-roof" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="var(--ms-icon-roof-top, #34D399)" />
      <stop offset="100%" stop-color="var(--ms-icon-roof-bot, #059669)" />
    </linearGradient>
    <linearGradient id="ms-brand-play" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="var(--ms-icon-play-top, #FFFFFF)" />
      <stop offset="100%" stop-color="var(--ms-icon-play-bot, #E2E8F0)" />
    </linearGradient>
  </defs>

  <!-- Soft ground shadow -->
  <path
    d="M242 104 C250 98 262 98 270 104 L408 212 C416 219 420 229 420 239 L420 378 C420 402 400 422 376 422 L136 422 C112 422 92 402 92 378 L92 239 C92 229 96 219 104 212 Z"
    fill="#000000"
    opacity="var(--ms-icon-shadow-opacity, 0.16)"
    transform="translate(0, 8)"
  />

  <!-- Shack body -->
  <path
    d="M242 104 C250 98 262 98 270 104 L408 212 C416 219 420 229 420 239 L420 378 C420 402 400 422 376 422 L136 422 C112 422 92 402 92 378 L92 239 C92 229 96 219 104 212 Z"
    fill="url(#ms-brand-body)"
    stroke="var(--ms-icon-stroke, #0F766E)"
    stroke-opacity="var(--ms-icon-stroke-opacity, 0.35)"
    stroke-width="6"
  />

  <!-- Film-strip sprockets -->
  <g fill="var(--ms-icon-sprocket, #A7F3D0)" opacity="var(--ms-icon-sprocket-opacity, 0.36)">
    <rect x="118" y="252" width="22" height="30" rx="7" />
    <rect x="118" y="300" width="22" height="30" rx="7" />
    <rect x="118" y="348" width="22" height="30" rx="7" />
    <rect x="372" y="252" width="22" height="30" rx="7" />
    <rect x="372" y="300" width="22" height="30" rx="7" />
    <rect x="372" y="348" width="22" height="30" rx="7" />
  </g>

  <!-- Play mark -->
  <path
    d="M218 264 C218 251 232 243 244 250 L318 296 C329 303 329 319 318 326 L244 372 C232 379 218 371 218 358 Z"
    fill="#000000"
    opacity="var(--ms-icon-play-shadow-opacity, 0.24)"
    transform="translate(0, 6)"
  />
  <path
    d="M218 264 C218 251 232 243 244 250 L318 296 C329 303 329 319 318 326 L244 372 C232 379 218 371 218 358 Z"
    fill="url(#ms-brand-play)"
  />

  <!-- Roof -->
  <path
    d="M76 226 L256 88 L436 226"
    fill="none"
    stroke="#000000"
    stroke-opacity="var(--ms-icon-shadow-opacity, 0.18)"
    stroke-width="34"
    stroke-linecap="round"
    stroke-linejoin="round"
    transform="translate(0, 8)"
  />
  <path
    d="M76 226 L256 88 L436 226"
    fill="none"
    stroke="url(#ms-brand-roof)"
    stroke-width="30"
    stroke-linecap="round"
    stroke-linejoin="round"
  />
  <path
    d="M94 212 L256 88 L418 212"
    fill="none"
    stroke="#FFFFFF"
    stroke-opacity="var(--ms-icon-roof-highlight-opacity, 0.45)"
    stroke-width="4.5"
    stroke-linecap="round"
    stroke-linejoin="round"
    transform="translate(0, -7)"
  />
</svg>
