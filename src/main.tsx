import { PointerEvent, StrictMode, useEffect, useRef, useState } from 'react';
import ReactDOM from 'react-dom/client';
import { ArrowLeft, Clock3, Eraser, RefreshCw, Send } from 'lucide-react';
import { closePluginWindow, invokePlugin, publishDialogMessage } from './host';
import './styles.css';

interface DrawResult {
  guess: string;
  answer: string;
  result: string;
  comment: string;
  abstract_level: string;
  emotion: string;
}

const COLORS = ['#15171a', '#e45d68', '#2fb67c', '#4f8cff', '#f2b84b', '#9b6de3', '#22a6a1', '#ffffff'];
const CANVAS_SIZE = 480;
const ROUND_MS = 30_000;

function DrawGuess() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null);
  const drawingRef = useRef(false);
  const lastPosRef = useRef<{ x: number; y: number } | null>(null);
  const rafRef = useRef<number | null>(null);
  const pendingPosRef = useRef<{ x: number; y: number } | null>(null);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const deadlineRef = useRef(0);
  const submittedRef = useRef(false);
  const startingRef = useRef(false);
  const submittingRef = useRef(false);
  const hasDrawingRef = useRef(false);
  const timeLeftRef = useRef(30);
  const roundRef = useRef(0);
  const mountedRef = useRef(true);

  const [answer, setAnswer] = useState('');
  const [color, setColor] = useState('#000');
  const [brushSize, setBrushSize] = useState(4);
  const [timeLeft, setTimeLeft] = useState(30);
  const [submitted, setSubmitted] = useState(false);
  const [result, setResult] = useState<DrawResult | null>(null);
  const [error, setError] = useState('');
  const [starting, setStarting] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [hasDrawing, setHasDrawing] = useState(false);
  const [expired, setExpired] = useState(false);

  const closeWindow = async () => {
    try {
      await closePluginWindow();
    } catch (reason) {
      setError(`关闭窗口失败：${String(reason)}`);
    }
  };

  const stopTimer = () => {
    if (timerRef.current !== null) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
  };

  const startCountdown = () => {
    stopTimer();
    timerRef.current = setInterval(() => {
      const leftMs = Math.max(0, deadlineRef.current - performance.now());
      timeLeftRef.current = leftMs;
      setTimeLeft(Math.ceil(leftMs / 1000));
      if (leftMs <= 0) {
        stopTimer();
        if (hasDrawingRef.current) void submitDrawing();
        else finishBlankRound();
      }
    }, 250);
  };

  const captureCanvas = (canvas: HTMLCanvasElement): string => {
    // Downscale before encoding: a 256px JPEG is a small fraction of the
    // 480px PNG payload, keeping the Vision request fast and cheap.
    const scaled = document.createElement('canvas');
    scaled.width = 256;
    scaled.height = 256;
    scaled.getContext('2d')?.drawImage(canvas, 0, 0, 256, 256);
    return scaled.toDataURL('image/jpeg', 0.85);
  };

  const clearCanvas = () => {
    const ctx = ctxRef.current;
    if (ctx) {
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(0, 0, CANVAS_SIZE, CANVAS_SIZE);
    }
    hasDrawingRef.current = false;
    setHasDrawing(false);
  };

  const finishBlankRound = () => {
    submittedRef.current = true;
    setSubmitted(true);
    setExpired(true);
    setError('');
    void invokePlugin<null>('reset_round').catch(() => undefined);
  };

  const fetchCharacterComment = async (round: number) => {
    try {
      const commented = await invokePlugin<DrawResult>('comment');
      if (round === roundRef.current && mountedRef.current && commented.comment) {
        setResult((current) => (current ? { ...current, comment: commented.comment } : current));
        void publishDialogMessage(commented.comment, commented.emotion || '正常')
          .catch((reason) => console.error('Unable to publish draw-and-guess comment', reason));
      }
    } catch {
      // The comment is best-effort; the round result is already displayed.
    }
  };

  const submitDrawing = async () => {
    if (submittedRef.current || !hasDrawingRef.current) return;
    submittedRef.current = true;
    submittingRef.current = true;
    setSubmitted(true);
    setSubmitting(true);
    const round = roundRef.current;
    stopTimer();
    const canvas = canvasRef.current;
    if (!canvas) {
      submittedRef.current = false;
      submittingRef.current = false;
      setSubmitted(false);
      setSubmitting(false);
      return;
    }
    try {
      const imageB64 = captureCanvas(canvas);
      const response = await invokePlugin<DrawResult>('submit_drawing', { imageB64 });
      if (round === roundRef.current && mountedRef.current) {
        setResult(response);
        const line = response.guess ? `我猜这是${response.guess}。` : '这幅画我暂时没猜出来。';
        void publishDialogMessage(line, response.emotion || '正常')
          .catch((reason) => console.error('Unable to publish draw-and-guess guess', reason));
        if (response.comment) {
          void publishDialogMessage(response.comment, response.emotion || '正常')
            .catch((reason) => console.error('Unable to publish draw-and-guess comment', reason));
        }
        void fetchCharacterComment(round);
      }
    } catch (reason) {
      if (round === roundRef.current && mountedRef.current) {
        submittedRef.current = false;
        setError(`提交失败：${String(reason)}`);
        setSubmitted(false);
        // Resume the countdown from the original deadline when it has not
        // passed yet, so the round can still complete.
        if (deadlineRef.current > performance.now()) startCountdown();
      }
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  };

  const startGame = async () => {
    if (startingRef.current || submittingRef.current) return;
    startingRef.current = true;
    setStarting(true);
    const round = ++roundRef.current;
    try {
      const word = await invokePlugin<string>('start_round');
      if (!word.trim()) throw new Error('未获取到题目');
      if (round !== roundRef.current) return;
      submittedRef.current = false;
      timeLeftRef.current = ROUND_MS;
      deadlineRef.current = performance.now() + ROUND_MS;
      setAnswer(word.trim());
      setTimeLeft(Math.ceil(ROUND_MS / 1000));
      setSubmitted(false);
      setResult(null);
      setError('');
      setExpired(false);
      clearCanvas();
      // Derive the remaining time from an absolute deadline so background-tab
      // timer throttling cannot stretch the round.
      startCountdown();
    } catch (reason) {
      if (round === roundRef.current) setError(`出题失败：${String(reason)}`);
    } finally {
      startingRef.current = false;
      setStarting(false);
    }
  };

  useEffect(() => {
    mountedRef.current = true;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = CANVAS_SIZE * dpr;
    canvas.height = CANVAS_SIZE * dpr;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.scale(dpr, dpr);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctxRef.current = ctx;
    clearCanvas();
    return () => {
      mountedRef.current = false;
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
      stopTimer();
      void invokePlugin<null>('reset_round').catch(() => undefined);
    };
  }, []);

  const getPos = (event: PointerEvent<HTMLCanvasElement>) => {
    const rect = canvasRef.current?.getBoundingClientRect();
    if (!rect) return null;
    return {
      x: (event.clientX - rect.left) * (CANVAS_SIZE / rect.width),
      y: (event.clientY - rect.top) * (CANVAS_SIZE / rect.height),
    };
  };

  const startDraw = (event: PointerEvent<HTMLCanvasElement>) => {
    if (submitted) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    const pos = getPos(event);
    const ctx = ctxRef.current;
    if (!pos || !ctx) return;
    drawingRef.current = true;
    lastPosRef.current = pos;
    ctx.beginPath();
    ctx.moveTo(pos.x, pos.y);
    ctx.lineTo(pos.x + 0.01, pos.y + 0.01);
    ctx.strokeStyle = color;
    ctx.lineWidth = brushSize;
    ctx.stroke();
    hasDrawingRef.current = true;
    setHasDrawing(true);
  };

  const draw = (event: PointerEvent<HTMLCanvasElement>) => {
    if (!drawingRef.current || submitted) return;
    const pos = getPos(event);
    if (!pos || !lastPosRef.current) return;
    pendingPosRef.current = pos;
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const target = pendingPosRef.current;
      const ctx = ctxRef.current;
      const last = lastPosRef.current;
      if (!target || !ctx || !last) return;
      pendingPosRef.current = null;
      lastPosRef.current = target;
      // Stroke only the new segment; the whole path is never re-rendered.
      ctx.beginPath();
      ctx.moveTo(last.x, last.y);
      ctx.lineTo(target.x, target.y);
      ctx.stroke();
    });
  };

  const endDraw = (event: PointerEvent<HTMLCanvasElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    drawingRef.current = false;
    pendingPosRef.current = null;
    lastPosRef.current = null;
  };

  return (
    <div className="draw-guess">
      <div className="dg-header">
        <button className="dg-back" type="button" onClick={() => void closeWindow()}>
          <ArrowLeft size={16} aria-hidden="true" /><span>返回</span>
        </button>
        <span className="dg-title">你画我猜</span>
        <div className={`dg-timer ${answer && !submitted && timeLeft <= 5 ? 'urgent' : ''}`}>
          <Clock3 size={14} aria-hidden="true" /><span>{answer ? `${timeLeft}s` : '--'}</span>
        </div>
      </div>
      <div className="dg-body">
        <div className="dg-canvas-area">
          <canvas ref={canvasRef} onPointerDown={startDraw} onPointerMove={draw} onPointerUp={endDraw} onPointerCancel={endDraw} aria-label="绘画画布" />
        </div>
        <aside className="dg-tools">
          {!answer ? (
            <div className="dg-empty">
              <div className="dg-empty-title">准备好了吗？</div>
              <button className="dg-primary" type="button" onClick={() => void startGame()} disabled={starting}>{starting ? '出题中' : '开始游戏'}</button>
            </div>
          ) : (
            <>
              <div className="dg-prompt"><span>题目</span><strong>{answer}</strong></div>
              {result || expired ? (
                <div className="dg-round-end">
                  {result ? (
                    <div className={`dg-result ${result.result === 'correct' ? 'correct' : 'incorrect'}`}>
                      <div className="dg-result-title">{result.result === 'correct' ? '猜对了！' : result.result === 'wrong' ? `猜成了「${result.guess}」` : '暂时没看懂'}</div>
                      <div className="dg-result-meta">答案：{result.answer} · 抽象程度：{result.abstract_level}</div>
                      {result.comment && <div className="dg-result-comment">{result.comment}</div>}
                    </div>
                  ) : (
                    <div className="dg-timeout"><strong>本轮超时</strong><span>还没有落笔，换一道题再试试。</span></div>
                  )}
                  <button className="dg-primary" type="button" onClick={() => void startGame()} disabled={starting}><RefreshCw size={14} /><span>{starting ? '出题中' : '再来一题'}</span></button>
                </div>
              ) : (
                <>
                  <div className="dg-section"><div className="dg-label">画笔颜色</div><div className="dg-colors">
                    {COLORS.map((swatch) => <button key={swatch} className={`dg-color ${color === swatch ? 'selected' : ''}`} type="button" aria-label={`选择颜色 ${swatch}`} aria-pressed={color === swatch} onClick={() => setColor(swatch)} style={{ backgroundColor: swatch }} />)}
                  </div></div>
                  <div className="dg-section"><div className="dg-label">粗细 <span>{brushSize}px</span></div><input type="range" min={1} max={16} value={brushSize} onChange={(event) => setBrushSize(Number(event.target.value))} aria-label="画笔粗细" /></div>
                  <div className="dg-actions">
                    <button className="dg-secondary" type="button" aria-label="清空画布" onClick={clearCanvas} disabled={submitted}><Eraser size={15} /></button>
                    <button className="dg-secondary" type="button" aria-label="换一题" onClick={() => void startGame()} disabled={starting || submitting}><RefreshCw size={15} /></button>
                  </div>
                  <button className="dg-primary dg-submit" type="button" onClick={() => void submitDrawing()} disabled={submitted || !hasDrawing}><Send size={14} /><span>{submitting ? '识别中' : hasDrawing ? '提交绘画' : '请先画几笔'}</span></button>
                </>
              )}
            </>
          )}
          {error && <div className="dg-error" role="alert">{error}</div>}
        </aside>
      </div>
    </div>
  );
}

const root = document.getElementById('root');
if (!root) throw new Error('Missing plugin root element');
ReactDOM.createRoot(root).render(<StrictMode><DrawGuess /></StrictMode>);
