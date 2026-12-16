import type { Message } from './types';

export const ROOM_MESSAGE_LIMIT = 120;

type LoadOlder = (before: string) => Promise<[id: string, content: string][]>;

export class InputHistory {
  private texts: string[];
  private before?: string;
  private index = -1;
  private loading = false;
  private revision = 0;

  constructor(roomId: string, messages: Message[]) {
    this.texts = messages
      .filter((m) => m.room_id === roomId && m.sender_kind === 'user' && m.sender_id == null && m.content.trim())
      .map((m) => m.content)
      .reverse();
    if (messages.length >= ROOM_MESSAGE_LIMIT) this.before = messages[0].id;
  }

  get current() {
    return this.texts[this.index] ?? '';
  }

  newer() {
    this.revision++;
    this.index = Math.max(-1, this.index - 1);
    return this.current;
  }

  async older(load: LoadOlder): Promise<string | undefined> {
    if (this.index + 1 === this.texts.length && this.before) {
      if (this.loading) return;
      const revision = this.revision;
      this.loading = true;
      try {
        const page = await load(this.before);
        this.before = page[page.length - 1]?.[0];
        for (const [, text] of page) this.texts.push(text);
      } finally {
        this.loading = false;
      }
      if (this.revision !== revision) return;
    }
    if (!this.texts.length) return '';
    if (this.index + 1 < this.texts.length) return this.texts[++this.index];
  }
}
