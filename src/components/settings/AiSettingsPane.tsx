import { useState } from 'react';
import Box from '@mui/material/Box';
import Button from '@mui/material/Button';
import Chip from '@mui/material/Chip';
import IconButton from '@mui/material/IconButton';
import InputAdornment from '@mui/material/InputAdornment';
import Stack from '@mui/material/Stack';
import TextField from '@mui/material/TextField';
import Typography from '@mui/material/Typography';
import VisibilityIcon from '@mui/icons-material/Visibility';
import VisibilityOffIcon from '@mui/icons-material/VisibilityOff';
import { call, getApi } from '../../api';
import { Hint } from '../Hint';
import { useAppStore } from '../../store/useAppStore';
import type { AiSettings } from '../../../shared/types';

type Busy = 'models' | 'test' | 'save' | null;
type Feedback = { ok: boolean; text: string } | null;

const messageOf = (err: unknown): string => (err instanceof Error ? err.message : String(err));

/**
 * 设置「AI 模型」分区：OpenAI 兼容端点的地址、密钥、模型配置，以及
 * 「获取模型列表」「测试调用」「保存」三个动作。
 *
 * 密钥输入框的小眼睛用 MUI IconButton + Visibility/VisibilityOff 切换明/密文；
 * 网络请求全部由 Rust 侧 reqwest 发出（见 ai_service.rs），不经 WebView fetch，
 * 因此本地/自建端点没有 CORS 问题，且复用「常规」分区的代理设置。
 */
export function AiSettingsPane(): JSX.Element {
  const saved = useAppStore((s) => s.aiSettings);
  const saveAiSettings = useAppStore((s) => s.saveAiSettings);
  const [draft, setDraft] = useState<AiSettings>(saved);
  const [showKey, setShowKey] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [busy, setBusy] = useState<Busy>(null);
  const [feedback, setFeedback] = useState<Feedback>(null);

  const patch = (next: Partial<AiSettings>) => {
    setDraft((prev) => ({ ...prev, ...next }));
    setFeedback(null);
  };
  const dirty =
    draft.baseUrl.trim() !== saved.baseUrl ||
    draft.apiKey.trim() !== saved.apiKey ||
    draft.model.trim() !== saved.model;
  const hasUrl = draft.baseUrl.trim() !== '';

  const handleFetchModels = async () => {
    setBusy('models');
    setFeedback(null);
    try {
      const list = await call(getApi().aiListModels(draft.baseUrl.trim(), draft.apiKey.trim()));
      setModels(list);
      // 用户还没填模型时，自动选中第一个，省一步点击
      if (draft.model.trim() === '' && list.length > 0) {
        setDraft((prev) => ({ ...prev, model: list[0] }));
      }
      setFeedback(
        list.length > 0
          ? { ok: true, text: `已获取 ${list.length} 个模型，点选或手填模型名` }
          : { ok: false, text: '接口返回的模型列表为空，请检查地址是否正确' }
      );
    } catch (err) {
      setModels([]);
      setFeedback({ ok: false, text: messageOf(err) });
    } finally {
      setBusy(null);
    }
  };

  const handleTest = async () => {
    setBusy('test');
    setFeedback(null);
    try {
      const result = await call(getApi().aiTestApi(draft.baseUrl.trim(), draft.apiKey.trim(), draft.model.trim()));
      setFeedback({ ok: result.ok, text: result.message });
    } catch (err) {
      setFeedback({ ok: false, text: messageOf(err) });
    } finally {
      setBusy(null);
    }
  };

  const handleSave = async () => {
    setBusy('save');
    setFeedback(null);
    try {
      const next = await saveAiSettings({
        baseUrl: draft.baseUrl.trim(),
        apiKey: draft.apiKey.trim(),
        model: draft.model.trim(),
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
    <Stack spacing={2} data-testid="settings-ai" className="animate__animated animate__fadeIn">
      <Stack direction="row" spacing={0.5} alignItems="center">
        <Typography variant="subtitle2">整体配置（全局共用）</Typography>
        <Hint
          testId="ai-endpoint-hint"
          text="这里配置的地址/密钥/模型供全应用所有 AI 功能共用（如「标签管理」的自动打标签）。支持 OpenAI / DeepSeek / Ollama / vLLM 等兼容 /models 与 /chat/completions 的服务；地址一般填到 /v1 这一层。请求由主进程发出，复用「常规」分区的代理；测试只发送一句 ping，不会上传本机照片。"
        />
      </Stack>

      <Stack spacing={1.5}>
        <TextField
          size="small"
          fullWidth
          label="API 地址"
          value={draft.baseUrl}
          onChange={(e) => patch({ baseUrl: e.target.value })}
          placeholder="https://api.openai.com/v1"
          inputProps={{ 'aria-label': 'API 地址' }}
        />

        <TextField
          size="small"
          fullWidth
          label="API 密钥"
          type={showKey ? 'text' : 'password'}
          value={draft.apiKey}
          onChange={(e) => patch({ apiKey: e.target.value })}
          placeholder="sk-...（本地服务可留空）"
          inputProps={{ 'aria-label': 'API 密钥' }}
          InputProps={{
            endAdornment: (
              <InputAdornment position="end">
                <IconButton
                  size="small"
                  edge="end"
                  aria-label={showKey ? '隐藏密钥' : '显示密钥'}
                  data-testid="ai-key-visibility"
                  onClick={() => setShowKey((v) => !v)}
                >
                  {showKey ? <VisibilityOffIcon fontSize="small" /> : <VisibilityIcon fontSize="small" />}
                </IconButton>
              </InputAdornment>
            ),
          }}
        />

        <TextField
          size="small"
          fullWidth
          label="模型"
          value={draft.model}
          onChange={(e) => patch({ model: e.target.value })}
          placeholder="输入或点选下方模型，如 gpt-4o-mini"
          inputProps={{ 'aria-label': '模型' }}
        />
      </Stack>

      <Stack direction="row" spacing={1} alignItems="center" flexWrap="wrap">
        <Button
          size="small"
          variant="outlined"
          disabled={!hasUrl || busy !== null}
          onClick={() => void handleFetchModels()}
          sx={{ textTransform: 'none' }}
        >
          获取模型列表
        </Button>
        <Button
          size="small"
          variant="outlined"
          disabled={!hasUrl || !draft.model.trim() || busy !== null}
          onClick={() => void handleTest()}
          sx={{ textTransform: 'none' }}
        >
          测试调用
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
        {busy !== null && (
          <Box sx={{ display: 'inline-flex', alignItems: 'center', gap: 0.75 }}>
            <div className="sk-pulse" style={{ width: 16, height: 16 }} />
          </Box>
        )}
      </Stack>

      {models.length > 0 && (
        <Box
          data-testid="ai-model-list"
          sx={{
            maxHeight: 132,
            overflowY: 'auto',
            p: 1,
            borderRadius: 'var(--ptm-r-md)',
            backgroundColor: 'var(--ptm-surface-2)',
            border: '1px solid var(--ptm-hairline)',
          }}
        >
          <Stack direction="row" spacing={0.75} flexWrap="wrap" useFlexGap>
            {models.map((m) => (
              <Chip
                key={m}
                size="small"
                label={m}
                clickable
                color={draft.model.trim() === m ? 'primary' : 'default'}
                variant={draft.model.trim() === m ? 'filled' : 'outlined'}
                onClick={() => patch({ model: m })}
              />
            ))}
          </Stack>
        </Box>
      )}

      {feedback && (
        <Typography
          data-testid="ai-feedback"
          variant="body2"
          sx={{ color: feedback.ok ? 'var(--ptm-success)' : 'var(--ptm-danger)' }}
        >
          {feedback.text}
        </Typography>
      )}

      <Typography variant="caption" color="text.secondary">
        密钥以明文保存在本机 settings.json，仅在本机使用；请勿在共用电脑上填写高权限密钥。
      </Typography>
    </Stack>
  );
}
