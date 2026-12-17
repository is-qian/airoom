import assert from 'node:assert/strict';
import test from 'node:test';
import { transferDraft } from '../src/transferDraft.ts';

test('plain selected text and existing Markdown handoffs still work', () => {
  const plain = transferDraft('支持右键转交', 'zh', 'feature');
  assert.equal(plain.explicit, false);
  assert.equal(plain.goal, '支持右键转交');
  assert.ok(plain.criteria.length);
  const md = transferDraft('任务要求：修复重连\n## 验收标准\n- [ ] 能收发\n- 主动关闭不重连', 'zh', 'feature');
  assert.equal(md.goal, '修复重连');
  assert.deepEqual(md.criteria, ['能收发', '主动关闭不重连']);
});
