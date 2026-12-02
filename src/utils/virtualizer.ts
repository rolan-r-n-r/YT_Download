import {
  measureElement as defaultMeasureElement,
  observeElementRect,
  type Rect,
  type Virtualizer,
} from '@tanstack/react-virtual';

/**
 * Delegates rect observation to `@tanstack/react-virtual`'s default observer
 * while ignoring 0x0 measurements so `initialRect` remains active when a panel
 * is hidden or rendered in jsdom without layout geometry.
 */
export function observeNonZeroRect<TScroll extends Element, TItem extends Element>(
  instance: Virtualizer<TScroll, TItem>,
  cb: (rect: Rect) => void
): void | (() => void) {
  return observeElementRect(instance, (rect) => {
    if (rect.height > 0 && rect.width > 0) {
      cb(rect);
    }
  });
}

/**
 * Prevents unlaid-out 0px item measurements (e.g. hidden tabs or jsdom) from
 * collapsing virtual rows to 0px and mounting the entire list at once.
 */
export function measureNonZeroElement<TScroll extends Element, TItem extends Element>(
  element: TItem,
  entry: ResizeObserverEntry | undefined,
  instance: Virtualizer<TScroll, TItem>
): number {
  const measured = defaultMeasureElement(element, entry, instance);
  if (measured > 0) return measured;
  const indexAttr = element.getAttribute(instance.options.indexAttribute);
  const index = indexAttr ? Number(indexAttr) : 0;
  return instance.options.estimateSize(Number.isFinite(index) ? index : 0);
}
