import { createPluginClient, type PluginHostAdapter, type PluginPayload } from '@yrchat/plugin-sdk';

const PLUGIN_ID = 'dev.yrchat.draw-guess';

interface MockDrawResult {
  guess: string;
  answer: string;
  result: string;
  comment: string;
  abstract_level: string;
  emotion: string;
}

const CATEGORY_WORDS: Record<string, string> = {
  动物: '小猫',
  食物: '苹果',
  自然: '太阳',
  交通: '自行车',
  日常用品: '雨伞',
};

let currentWord = '太阳';

const previewHost: PluginHostAdapter = {
  async invoke<T>(operation: string, payload: PluginPayload): Promise<T> {
    if (operation === 'start_round') {
      currentWord = CATEGORY_WORDS[String(payload.category ?? '')] ?? '太阳';
      return currentWord as T;
    }
    if (operation === 'submit_drawing') {
      return {
        guess: currentWord,
        answer: currentWord,
        result: 'correct',
        comment: '开发预览使用本地模拟结果。',
        abstract_level: '低',
        emotion: '正常',
      } satisfies MockDrawResult as T;
    }
    if (operation === 'comment') {
      return {
        guess: currentWord,
        answer: currentWord,
        result: 'correct',
        comment: '画得真像，我一眼就认出来了。',
        abstract_level: '低',
        emotion: '正常',
      } satisfies MockDrawResult as T;
    }
    // `reset_round` and every other operation resolve to null.
    return null as T;
  },
  async close(): Promise<void> {},
};

const host = createPluginClient(PLUGIN_ID, { fallback: previewHost });

export async function invokePlugin<T>(operation: string, payload: Record<string, unknown> = {}): Promise<T> {
  return host.invoke<T>(operation, payload);
}

export async function closePluginWindow(): Promise<void> {
  await host.close();
}

export async function publishDialogMessage(text: string, emotion = '正常'): Promise<void> {
  await host.publishMessage(text, emotion);
}
