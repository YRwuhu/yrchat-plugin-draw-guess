import { createPluginClient, type PluginHostAdapter } from '@yrchat/plugin-sdk';

const PLUGIN_ID = 'dev.yrchat.draw-guess';

interface MockDrawResult {
  guess: string;
  answer: string;
  result: string;
  comment: string;
  abstract_level: string;
}

const previewHost: PluginHostAdapter = {
  async invoke<T>(operation: string): Promise<T> {
    if (operation === 'start_round') return '太阳' as T;
    if (operation === 'submit_drawing') {
      return {
        guess: '太阳',
        answer: '太阳',
        result: '猜对了',
        comment: '开发预览使用本地模拟结果。',
        abstract_level: '低',
      } satisfies MockDrawResult as T;
    }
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
