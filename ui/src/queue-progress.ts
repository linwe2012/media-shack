import { mount, unmount } from 'svelte';
import QueueProgress from './QueueProgress.svelte';

export type QueueProgressView = {
  percent: number;
  summary: string;
  detailed: boolean;
};

type ProgressController = { update: (next: QueueProgressView) => void };
const mounted = new WeakMap<HTMLElement, ProgressController>();

export function renderQueueProgress(target: HTMLElement, view: QueueProgressView): void {
  let controller = mounted.get(target);
  if (controller && !target.querySelector('[data-svelte-progress-root]')) {
    unmount(controller);
    mounted.delete(target);
    controller = undefined;
  }
  if (!controller) {
    controller = mount(QueueProgress, { target, renderer: undefined });
    mounted.set(target, controller);
  }
  controller.update(view);
}

export function clearQueueProgress(target: HTMLElement): void {
  const controller = mounted.get(target);
  if (!controller) return;
  unmount(controller);
  mounted.delete(target);
}
