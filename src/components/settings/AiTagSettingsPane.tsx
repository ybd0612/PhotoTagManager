import { useState } from 'react';
import Button from '@mui/material/Button';
import Stack from '@mui/material/Stack';
import TextField from '@mui/material/TextField';
import Typography from '@mui/material/Typography';
import { Hint } from '../Hint';
import { useAppStore } from '../../store/useAppStore';
import type { AiTagSettings } from '../../../shared/types';

type Busy = 'save' | null;
type Feedback = { ok: boolean; text: string } | null;

const messageOf = (err: unknown): string => (err instanceof Error ? err.message : String(err));

/**
 * 设置「标签管理」分区：AI 自动打标签的提示词配置。
 *
 * - 系统提示词由主程序固定（不落盘、只读展示），负责把模型输出钉死成程序可解析的
 *   「英文逗号分隔、只输出标签」格式；
 * - 用户提示词可在文本域里改，默认由后端下发，支持一键「恢复默认」；
 * - 共用「AI 模型」分区的全局端点配置（地址/密钥/模型），不在这里重复填。
 */
export function AiTagSettingsPane(): JSX.Element {
  const saved = useAppStore((s) => s.aiTagSettings);
  const saveAiTagSettings = useAppStore((s) => s.saveAiTagSettings);
  const aiSettings = useAppStore((s) => s.aiSettings);
  const [draft, setDraft] = useState<AiTagSettings>(saved);
  const [busy, setBusy] = useState<Busy>(null);
  const [feedback, setFeedback] = useState<Feedback>(null);

  // 后端或旧版 IPC 可能没带 systemPrompt / defaultUserPrompt，兜成空串避免 .trim() 抛异常白屏
  const systemPrompt = draft.systemPrompt ?? '';
  const defaultUserPrompt = draft.defaultUserPrompt ?? '';
  const dirty = (draft.userPrompt ?? '').trim() !== (saved.userPrompt ?? '').trim();
  const configured = (aiSettings.baseUrl ?? '').trim() !== '' && (aiSettings.model ?? '').trim() !== '';

  const handleSave = async () => {
    setBusy('save');
    setFeedback(null);
    try {
      const next = await saveAiTagSettings({
        userPrompt: (draft.userPrompt ?? '').trim(),
        systemPrompt,
        defaultUserPrompt,
      });
      setDraft(next);
      setFeedback({ ok: true, text: '已保存' });
    } catch (err) {
      setFeedback({ ok: false, text: messageOf(err) });
    } finally {
      setBusy(null);
    }
  };

  return (
    <Stack spacing={2} data-testid="settings-ai-tag" className="animate__animated animate__fadeIn">
      <Stack direction="row" spacing={0.5} alignItems="center">
        <Typography variant="subtitle2">AI 自动标签化</Typography>
        <Hint
          testId="ai-tag-hint"
          text="复用「AI 模型」分区的全局地址/密钥/模型，需选用支持图片识别的视觉模型（如 gpt-4o、qwen-vl）。在图片详情点「AI 打标签」后，模型返回的建议标签会先展示给你确认，只有确认才写入 XMP。"
        />
      </Stack>

      {!configured && (
        <Typography variant="caption" data-testid="ai-tag-not-configured" sx={{ color: 'var(--ptm-warning)' }}>
          尚未配置全局 AI 模型：请先在「AI 模型」分区填写 API 地址与模型并保存。
        </Typography>
      )}

      <Stack spacing={1}>
        <Stack direction="row" spacing={0.5} alignItems="center">
          <Typography variant="body2">系统提示词（固定）</Typography>
          <Hint text="由程序固定，用于保证最终输出为「英文逗号分隔、只输出标签」，供程序稳定解析；不随用户提示词改动，也不落盘。" />
        </Stack>
        <TextField
          size="small"
          fullWidth
          multiline
          minRows={3}
          value={systemPrompt}
          InputProps={{ readOnly: true }}
          inputProps={{ 'aria-label': '系统提示词', 'data-testid': 'ai-tag-system-prompt' }}
          sx={{
            '& .MuiInputBase-root': { bgcolor: 'var(--ptm-surface-2)', alignItems: 'flex-start' },
            '& textarea': { color: 'text.secondary', fontSize: '0.8rem' },
          }}
        />
      </Stack>

      <Stack spacing={1}>
        <Stack direction="row" spacing={0.5} alignItems="center">
          <Typography variant="body2">用户提示词</Typography>
          <Hint text="描述标签提取规则与参考风格，可自由修改；留空时恢复默认提示词。模型最终输出仍受上方系统提示词约束。" />
        </Stack>
        <TextField
          size="small"
          fullWidth
          multiline
          minRows={10}
          value={draft.userPrompt ?? ''}
          onChange={(e) => {
            setDraft((prev) => ({ ...prev, userPrompt: e.target.value }));
            setFeedback(null);
          }}
          placeholder="输入标签提取提示词…"
          inputProps={{ 'aria-label': '用户提示词', 'data-testid': 'ai-tag-user-prompt' }}
        />
      </Stack>

      <Stack direction="row" spacing={1} alignItems="center" flexWrap="wrap">
        <Button
          size="small"
          variant="outlined"
          disabled={busy !== null || (draft.userPrompt ?? '').trim() === defaultUserPrompt.trim()}
          onClick={() => {
            setDraft((prev) => ({ ...prev, userPrompt: defaultUserPrompt }));
            setFeedback(null);
          }}
          sx={{ textTransform: 'none' }}
        >
          恢复默认
        </Button>
        <Button
          size="small"
          variant="contained"
          disabled={!dirty || busy !== null}
          onClick={() => void handleSave()}
          sx={{ textTransform: 'none' }}
        >
          保存
        </Button>
      </Stack>

      {feedback && (
        <Typography
          data-testid="ai-tag-feedback"
          variant="body2"
          sx={{ color: feedback.ok ? 'var(--ptm-success)' : 'var(--ptm-danger)' }}
        >
          {feedback.text}
        </Typography>
      )}

      <Typography variant="caption" color="text.secondary">
        打标签时图片会缩放到长边 1568px 后发给你在「AI 模型」中填写的服务端；建议标签需你确认后才写入本机照片的 XMP。
      </Typography>
    </Stack>
  );
}
