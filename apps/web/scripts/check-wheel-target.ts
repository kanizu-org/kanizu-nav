/**
 * Unit tests for `shouldForwardMapWheel`. Run: `npm --prefix apps/web run test:wheel`
 */
import assert from 'node:assert/strict';
import { shouldForwardMapWheel } from '../src/components/map/wheelTarget.ts';

class MockNode {
  parentElement: MockElement | null = null;
  children: MockNode[] = [];

  appendChild<T extends MockNode>(child: T): T {
    child.parentElement = this instanceof MockElement ? this : null;
    this.children.push(child);
    return child;
  }

  contains(other: MockNode | null): boolean {
    if (!other) return false;
    if (other === this) return true;
    for (const child of this.children) {
      if (child.contains(other)) return true;
    }
    return false;
  }
}

class MockElement extends MockNode {
  readonly tagName: string;
  readonly classes: Set<string>;

  constructor(tagName: string, ...classNames: string[]) {
    super();
    this.tagName = tagName.toUpperCase();
    this.classes = new Set(classNames);
  }

  closest(selector: string): MockElement | null {
    const className = selector.startsWith('.') ? selector.slice(1) : null;
    let cur: MockElement | null = this;
    while (cur) {
      if (className ? cur.classes.has(className) : cur.tagName === selector.toUpperCase()) {
        return cur;
      }
      cur = cur.parentElement;
    }
    return null;
  }
}

class MockSVGElement extends MockElement {}
class MockText extends MockNode {}

const prevNode = globalThis.Node;
const prevElement = globalThis.Element;
Object.assign(globalThis, { Node: MockNode, Element: MockElement });

try {
  const app = new MockElement('div', 'sn-app');

  const canvasHost = app.appendChild(new MockElement('div', 'sn-canvas'));
  const glCanvas = canvasHost.appendChild(new MockElement('canvas'));
  const canvasText = canvasHost.appendChild(new MockText());

  const markers = app.appendChild(new MockElement('div', 'sn-markers'));
  const markerBtn = markers.appendChild(new MockElement('button', 'sn-marker'));
  const markerIcon = markerBtn.appendChild(new MockElement('span', 'sn-marker__icon'));
  const markerSvg = markerIcon.appendChild(new MockSVGElement('svg'));
  const markerPath = markerSvg.appendChild(new MockSVGElement('path'));
  const markerLabel = markerBtn.appendChild(new MockElement('span', 'sn-marker__label'));
  const markerLabelText = markerLabel.appendChild(new MockText());

  const slabBtn = markers.appendChild(new MockElement('button', 'sn-slab'));
  const slabBadge = slabBtn.appendChild(new MockElement('span', 'sn-slab__badge'));

  const edgeMark = markers.appendChild(new MockElement('button', 'sn-edgemark'));
  const edgeMarkText = edgeMark.appendChild(new MockText());

  const sidebar = app.appendChild(new MockElement('aside', 'sn-sidebar'));
  const sidebarScroll = sidebar.appendChild(new MockElement('div', 'sn-sidebar__scroll'));
  const sidebarText = sidebarScroll.appendChild(new MockText());

  const sheet = app.appendChild(new MockElement('section', 'sn-sheet'));
  const sheetBody = sheet.appendChild(new MockElement('div', 'sn-sheet__scroll'));

  const drawer = app.appendChild(new MockElement('div', 'sn-drawer'));
  const drawerPopup = drawer.appendChild(new MockElement('div', 'sn-drawer__popup'));

  const allFloors = app.appendChild(new MockElement('div', 'sn-all-floors'));
  const allFloorsBtn = allFloors.appendChild(new MockElement('button'));

  const floorRail = app.appendChild(new MockElement('nav', 'sn-rail', 'sn-rail--scrollable'));
  const floorRailList = floorRail.appendChild(new MockElement('div', 'sn-rail__list'));
  const floorRailCell = floorRailList.appendChild(new MockElement('button', 'sn-rail__cell'));
  const floorRailAll = floorRail.appendChild(new MockElement('button', 'sn-rail__all'));

  const popover = app.appendChild(new MockElement('div', 'sn-popover'));
  const popoverBtn = popover.appendChild(new MockElement('button'));

  const detachedText = new MockText();
  const nonNodeTarget = new EventTarget();

  const host = canvasHost as unknown as Node;

  // Canvas host and its children
  assert.equal(shouldForwardMapWheel(canvasHost as unknown as EventTarget, host), true, 'canvas host');
  assert.equal(shouldForwardMapWheel(glCanvas as unknown as EventTarget, host), true, 'canvas child');
  assert.equal(shouldForwardMapWheel(canvasText as unknown as EventTarget, host), true, 'canvas text child');

  // Map markers, icons, slabs, and edge marks inside .sn-markers
  assert.equal(shouldForwardMapWheel(markers as unknown as EventTarget, host), true, '.sn-markers root');
  assert.equal(shouldForwardMapWheel(markerBtn as unknown as EventTarget, host), true, '.sn-marker button');
  assert.equal(shouldForwardMapWheel(markerIcon as unknown as EventTarget, host), true, '.sn-marker span icon');
  assert.equal(shouldForwardMapWheel(markerSvg as unknown as EventTarget, host), true, '.sn-marker svg icon');
  assert.equal(shouldForwardMapWheel(markerPath as unknown as EventTarget, host), true, '.sn-marker svg path');
  assert.equal(shouldForwardMapWheel(markerLabelText as unknown as EventTarget, host), true, '.sn-marker text node');
  assert.equal(shouldForwardMapWheel(slabBtn as unknown as EventTarget, host), true, '.sn-slab button');
  assert.equal(shouldForwardMapWheel(slabBadge as unknown as EventTarget, host), true, '.sn-slab child');
  assert.equal(shouldForwardMapWheel(edgeMark as unknown as EventTarget, host), true, '.sn-edgemark button');
  assert.equal(shouldForwardMapWheel(edgeMarkText as unknown as EventTarget, host), true, '.sn-edgemark text node');

  // Chrome, sheets, sidebars, drawers, floor grids, popovers, and non-map targets
  assert.equal(shouldForwardMapWheel(app as unknown as EventTarget, host), false, '.sn-app root');
  assert.equal(shouldForwardMapWheel(sidebar as unknown as EventTarget, host), false, '.sn-sidebar');
  assert.equal(shouldForwardMapWheel(sidebarScroll as unknown as EventTarget, host), false, '.sn-sidebar child');
  assert.equal(shouldForwardMapWheel(sidebarText as unknown as EventTarget, host), false, '.sn-sidebar text');
  assert.equal(shouldForwardMapWheel(sheet as unknown as EventTarget, host), false, '.sn-sheet');
  assert.equal(shouldForwardMapWheel(sheetBody as unknown as EventTarget, host), false, '.sn-sheet child');
  assert.equal(shouldForwardMapWheel(drawer as unknown as EventTarget, host), false, '.sn-drawer');
  assert.equal(shouldForwardMapWheel(drawerPopup as unknown as EventTarget, host), false, '.sn-drawer child');
  assert.equal(shouldForwardMapWheel(allFloors as unknown as EventTarget, host), false, '.sn-all-floors');
  assert.equal(shouldForwardMapWheel(allFloorsBtn as unknown as EventTarget, host), false, '.sn-all-floors child');
  assert.equal(shouldForwardMapWheel(floorRail as unknown as EventTarget, host), false, '.sn-rail');
  assert.equal(shouldForwardMapWheel(floorRailList as unknown as EventTarget, host), false, '.sn-rail__list');
  assert.equal(shouldForwardMapWheel(floorRailCell as unknown as EventTarget, host), false, '.sn-rail__cell');
  assert.equal(shouldForwardMapWheel(floorRailAll as unknown as EventTarget, host), false, '.sn-rail__all');
  assert.equal(shouldForwardMapWheel(popoverBtn as unknown as EventTarget, host), false, 'popover chrome');
  assert.equal(shouldForwardMapWheel(detachedText as unknown as EventTarget, host), false, 'detached text');
  assert.equal(shouldForwardMapWheel(nonNodeTarget, host), false, 'non-Node EventTarget');
  assert.equal(shouldForwardMapWheel(null, host), false, 'null target');

  console.log('check-wheel-target: all 31 assertions passed');
} finally {
  Object.assign(globalThis, { Node: prevNode, Element: prevElement });
}
