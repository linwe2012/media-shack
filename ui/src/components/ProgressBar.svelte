<script lang="ts">
  interface Props {
    pct?: number;
    indeterminate?: boolean;
    tone?: 'accent' | 'ok' | 'warn' | 'err';
    height?: number;
    ariaLabel?: string;
    className?: string;
    style?: string;
  }

  let {
    pct = 0,
    indeterminate = false,
    tone = 'accent',
    height = 6,
    ariaLabel = 'Progress',
    className = '',
    style = '',
  }: Props = $props();

  let clamped = $derived(Math.max(0, Math.min(100, Number.isFinite(pct) ? pct : 0)));
  let trackStyle = $derived(style ? `height:${height}px;${style}` : `height:${height}px;`);
</script>

<div
  class={`progress-track ms-progress-track ${className}`.trim()}
  style={trackStyle}
  role="progressbar"
  aria-label={ariaLabel}
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={indeterminate ? undefined : Math.round(clamped)}
>
  <div
    class="progress-fill ms-progress-fill tone-{tone}"
    class:is-indeterminate={indeterminate}
    style={indeterminate ? undefined : `width:${clamped}%;`}
  ></div>
</div>
