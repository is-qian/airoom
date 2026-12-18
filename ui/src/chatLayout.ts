import { storagePrefix } from './ssh';

export type SplitDirection = 'horizontal' | 'vertical';

export interface ChatLayoutLeaf {
  type: 'leaf';
  paneId: string;
  roomId: string | null;
}

export interface ChatLayoutSplit {
  type: 'split';
  splitId: string;
  direction: SplitDirection;
  ratio: number;
  first: ChatLayoutNode;
  second: ChatLayoutNode;
}

export type ChatLayoutNode = ChatLayoutLeaf | ChatLayoutSplit;

const LAYOUT_STORAGE_PREFIX = storagePrefix + 'airoom_chat_layout_v1:';
const MIN_SPLIT_RATIO = 0.2;
const MAX_SPLIT_RATIO = 0.8;

function nextId(prefix: string): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return `${prefix}-${crypto.randomUUID().slice(0, 8)}`;
  }
  return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

export function clampSplitRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return 0.5;
  return Math.min(MAX_SPLIT_RATIO, Math.max(MIN_SPLIT_RATIO, ratio));
}

export function makeLeaf(roomId: string | null, paneId = nextId('pane')): ChatLayoutLeaf {
  return { type: 'leaf', paneId, roomId };
}

export function collectLeaves(node: ChatLayoutNode): ChatLayoutLeaf[] {
  if (node.type === 'leaf') return [node];
  return [...collectLeaves(node.first), ...collectLeaves(node.second)];
}

export function findLeaf(node: ChatLayoutNode, paneId: string): ChatLayoutLeaf | null {
  if (node.type === 'leaf') {
    return node.paneId === paneId ? node : null;
  }
  return findLeaf(node.first, paneId) ?? findLeaf(node.second, paneId);
}

export function updateLeafRoom(
  node: ChatLayoutNode,
  paneId: string,
  roomId: string | null,
): ChatLayoutNode {
  if (node.type === 'leaf') {
    return node.paneId === paneId ? { ...node, roomId } : node;
  }
  const first = updateLeafRoom(node.first, paneId, roomId);
  const second = updateLeafRoom(node.second, paneId, roomId);
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

export function splitPaneNode(
  node: ChatLayoutNode,
  paneId: string,
  direction: SplitDirection,
  secondRoomId: string | null,
): { tree: ChatLayoutNode; newPaneId: string } {
  const created = makeLeaf(secondRoomId);
  const visit = (cur: ChatLayoutNode): ChatLayoutNode => {
    if (cur.type === 'leaf') {
      if (cur.paneId !== paneId) return cur;
      return {
        type: 'split',
        splitId: nextId('split'),
        direction,
        ratio: 0.5,
        first: cur,
        second: created,
      };
    }
    const first = visit(cur.first);
    const second = visit(cur.second);
    if (first === cur.first && second === cur.second) return cur;
    return { ...cur, first, second };
  };
  return { tree: visit(node), newPaneId: created.paneId };
}

export function closePaneNode(node: ChatLayoutNode, paneId: string): ChatLayoutNode {
  if (node.type === 'leaf') return node;
  if (node.first.type === 'leaf' && node.first.paneId === paneId) {
    return node.second;
  }
  if (node.second.type === 'leaf' && node.second.paneId === paneId) {
    return node.first;
  }
  const first = closePaneNode(node.first, paneId);
  const second = closePaneNode(node.second, paneId);
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

export function updateSplitRatio(
  node: ChatLayoutNode,
  splitId: string,
  ratio: number,
): ChatLayoutNode {
  if (node.type === 'leaf') return node;
  if (node.splitId === splitId) {
    return { ...node, ratio: clampSplitRatio(ratio) };
  }
  const first = updateSplitRatio(node.first, splitId, ratio);
  const second = updateSplitRatio(node.second, splitId, ratio);
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

export function sanitizeLayout(
  node: ChatLayoutNode,
  validRoomIds: Set<string>,
  fallbackRoomId: string | null,
): ChatLayoutNode {
  if (node.type === 'leaf') {
    const valid = node.roomId && validRoomIds.has(node.roomId) ? node.roomId : fallbackRoomId;
    return valid === node.roomId ? node : { ...node, roomId: valid };
  }
  return {
    ...node,
    ratio: clampSplitRatio(node.ratio),
    first: sanitizeLayout(node.first, validRoomIds, fallbackRoomId),
    second: sanitizeLayout(node.second, validRoomIds, fallbackRoomId),
  };
}

function isValidLayoutNode(raw: unknown): raw is ChatLayoutNode {
  if (!raw || typeof raw !== 'object') return false;
  const obj = raw as Record<string, unknown>;
  if (obj.type === 'leaf') {
    return (
      typeof obj.paneId === 'string' &&
      obj.paneId.length > 0 &&
      (obj.roomId === null || typeof obj.roomId === 'string')
    );
  }
  if (obj.type === 'split') {
    return (
      typeof obj.splitId === 'string' &&
      (obj.direction === 'horizontal' || obj.direction === 'vertical') &&
      typeof obj.ratio === 'number' &&
      isValidLayoutNode(obj.first) &&
      isValidLayoutNode(obj.second)
    );
  }
  return false;
}

export function loadWorkspaceLayout(
  workspaceId: string,
): { tree: ChatLayoutNode; focusedPaneId: string } | null {
  try {
    const raw = window.localStorage.getItem(`${LAYOUT_STORAGE_PREFIX}${workspaceId}`);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as { tree?: unknown; focusedPaneId?: unknown };
    if (!isValidLayoutNode(parsed.tree)) return null;
    const leaves = collectLeaves(parsed.tree);
    if (leaves.length === 0) return null;
    const focused =
      typeof parsed.focusedPaneId === 'string' &&
      leaves.some((l) => l.paneId === parsed.focusedPaneId)
        ? parsed.focusedPaneId
        : leaves[0].paneId;
    return { tree: parsed.tree, focusedPaneId: focused };
  } catch {
    return null;
  }
}

export function saveWorkspaceLayout(
  workspaceId: string,
  tree: ChatLayoutNode,
  focusedPaneId: string,
): void {
  try {
    window.localStorage.setItem(
      `${LAYOUT_STORAGE_PREFIX}${workspaceId}`,
      JSON.stringify({ tree, focusedPaneId }),
    );
  } catch {
    // Ignore storage write errors
  }
}
