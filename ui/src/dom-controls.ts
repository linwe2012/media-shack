export function controlValue(event: Event): string {
  const target = event.target;
  if (target instanceof HTMLInputElement || target instanceof HTMLSelectElement || target instanceof HTMLTextAreaElement) {
    return target.value;
  }
  return "";
}

export function controlChecked(event: Event): boolean {
  return event.target instanceof HTMLInputElement && event.target.checked;
}

export function asElement(target: EventTarget | null): Element | null {
  return target instanceof Element ? target : null;
}
