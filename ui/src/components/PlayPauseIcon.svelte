<script lang="ts">
  interface Props {
    showPlay: boolean;
    size?: number;
  }

  let { showPlay, size = 12 }: Props = $props();
</script>

<span
  class="ms-pp-wrap"
  class:is-play={showPlay}
  style:width={`${size}px`}
  style:height={`${size}px`}
  aria-hidden="true"
>
  <svg
    class="ms-pp-layer ms-pp-pause"
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill="currentColor"
  >
    <rect x="5.5" y="4" width="4.5" height="16" rx="1.2" />
    <rect x="14" y="4" width="4.5" height="16" rx="1.2" />
  </svg>
  <svg
    class="ms-pp-layer ms-pp-play"
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill="currentColor"
  >
    <path d="M7 4.5v15l12.5-7.5z" />
  </svg>
</span>

<style>
  .ms-pp-wrap {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .ms-pp-layer {
    position: absolute;
    inset: 0;
    transform-origin: center;
  }

  .ms-pp-pause {
    opacity: 1;
    transform: scale(1) rotate(0deg);
  }

  .ms-pp-play {
    opacity: 0;
    transform: scale(0.55) rotate(-35deg);
  }

  .ms-pp-wrap.is-play .ms-pp-pause {
    opacity: 0;
    transform: scale(0.55) rotate(35deg);
  }

  .ms-pp-wrap.is-play .ms-pp-play {
    opacity: 1;
    transform: scale(1) rotate(0deg);
  }

  @media (prefers-reduced-motion: no-preference) {
    .ms-pp-layer {
      transition:
        opacity var(--motion-notice, 180ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1)),
        transform var(--motion-notice, 180ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }
  }
</style>
