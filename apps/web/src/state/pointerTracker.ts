let pointerCount = 0;

export function isPointerDown(): boolean {
  return pointerCount > 0;
}

export function incrementPointers(): void {
  pointerCount++;
}

export function decrementPointers(): void {
  pointerCount = Math.max(0, pointerCount - 1);
}

export function resetPointers(): void {
  pointerCount = 0;
}
