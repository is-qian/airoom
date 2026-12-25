export const ERROR_HISTORY_LIMIT = 100;

export interface ErrorNotice {
  id: number;
  message: string;
  time: number;
  source?: string;
}

interface ErrorHistory {
  items: ErrorNotice[];
  unread: number;
  open: boolean;
}

type Action =
  | { type: 'add'; notice: Omit<ErrorNotice, 'id'> }
  | { type: 'open' | 'close' | 'clear' };

export const emptyErrorHistory: ErrorHistory = { items: [], unread: 0, open: false };

export function errorHistory(state: ErrorHistory, action: Action): ErrorHistory {
  switch (action.type) {
    case 'add': {
      const id = (state.items[0]?.id ?? 0) + 1;
      const items = [{ ...action.notice, id }, ...state.items].slice(0, ERROR_HISTORY_LIMIT);
      return { ...state, items, unread: state.open ? 0 : Math.min(state.unread + 1, items.length) };
    }
    case 'open':
      return { ...state, open: true, unread: 0 };
    case 'close':
      return { ...state, open: false };
    case 'clear':
      return { ...emptyErrorHistory, open: state.open };
  }
}
