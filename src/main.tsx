import { PointerEvent, StrictMode, useEffect, useRef, useState } from 'react';
import ReactDOM from 'react-dom/client';
import { Eraser, RefreshCw, Send, Undo2, X } from 'lucide-react';
import { closePluginWindow, invokePlugin, publishDialogMessage } from './host';
import './theme.css';
import './styles.css';

interface DrawResult {
  guess: string;
  answer: string;
  result: string;
  comment: string;
  abstract_level: string;
  emotion: string;
}

interface Point {
  x: number;
  y: number;
}

interface Stroke {
  color: string;
  size: number;
  points: Point[];
}

type HistoryEntry = { kind: 'stroke'; stroke: Stroke } | { kind: 'clear' };

interface Score {
  correct: number;
  wrong: number;
  streak: number;
  best: number;
}

const COLORS = ['#15171a', '#e45d68', '#2fb67c', '#4f8cff', '#f2b84b', '#9b6de3', '#22a6a1', '#ffffff'];
const COLOR_NAMES = ['墨黑', '朱红', '草绿', '天蓝', '明黄', '淡紫', '青绿', '白色'];
const CATEGORIES = ['任意', '动物', '食物', '日常用品', '自然', '交通'] as const;
type Category = (typeof CATEGORIES)[number];

const CANVAS_SIZE = 480;
const ROUND_MS = 30_000;
const SCORE_STORAGE_KEY = 'yrchat.draw-guess.score.v1';

function loadScore(): Score {
  try {
    const raw = window.localStorage.getItem(SCORE_STORAGE_KEY);
    if (!raw) return { correct: 0, wrong: 0, streak: 0, best: 0 };
    const parsed = JSON.parse(raw) as Partial<Score>;
    return {
      correct: Number(parsed.correct) || 0,
      wrong: Number(parsed.wrong) || 0,
      streak: Number(parsed.streak) || 0,
      best: Number(parsed.best) || 0,
    };
  } catch {
    return { correct: 0, wrong: 0, streak: 0, best: 0 };
  }
}

function CategoryPicker({
  category,
  onSelect,
}: {
  category: Category;
  onSelect: (next: Category) => void;
}) {
  return (
    <div className="dg-field">
      <span className="dg-label">题目类别</span>
      <div className="dg-categories">
        {CATEGORIES.map((item) => (
          <button
            key={item}
            type="button"
            className={`yr-btn small dg-category${category === item ? ' active' : ''}`}
            aria-pressed={category === item}
            onClick={() => onSelect(item)}
          >
            {item}
          </button>
        ))}
      </div>
    </div>
  );
}

function DrawGuess() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null);
  const drawingRef = useRef(false);
  const lastPosRef = useRef<Point | null>(null);
  const rafRef = useRef<number | null>(null);
  const pendingPosRef = useRef<Point | null>(null);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const deadlineRef = useRef(0);
  const submittedRef = useRef(false);
  const startingRef = useRef(false);
  const submittingRef = useRef(false);
  const hasDrawingRef = useRef(false);
  const timeLeftRef = useRef(ROUND_MS);
  const roundRef = useRef(0);
  const mountedRef = useRef(true);
  const historyRef = useRef<HistoryEntry[]>([]);
  const strokeRef = useRef<Stroke | null>(null);

  const [answer, setAnswer] = useState('');
  const [category, setCategory] = useState<Category>('任意');
  const [color, setColor] = useState(COLORS[0]);
  const [brushSize, setBrushSize] = useState(4);
  const [timeLeft, setTimeLeft] = useState(Math.ceil(ROUND_MS / 1000));
  const [timeLeftMs, setTimeLeftMs] = useState(ROUND_MS);
  const [submitted, setSubmitted] = useState(false);
  const [result, setResult] = useState<DrawResult | null>(null);
  const [error, setError] = useState('');
  const [starting, setStarting] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [hasDrawing, setHasDrawing] = useState(false);
  const [historyVersion, setHistoryVersion] = useState(0);
  const [expired, setExpired] = useState(false);
  const [score, setScore] = useState<Score>(loadScore);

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
      setTimeLeftMs(leftMs);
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

  // Every history mutation goes through here so the undo and clear buttons
  // re-render and the derived drawing flag stays in sync.
  const syncHistory = () => {
    const drawing = historyRef.current.some((entry) => entry.kind === 'stroke');
    hasDrawingRef.current = drawing;
    setHasDrawing(drawing);
    setHistoryVersion((version) => version + 1);
  };

  const redraw = () => {
    const ctx = ctxRef.current;
    if (!ctx) return;
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, CANVAS_SIZE, CANVAS_SIZE);
    for (const entry of historyRef.current) {
      if (entry.kind === 'clear') {
        ctx.fillStyle = '#ffffff';
        ctx.fillRect(0, 0, CANVAS_SIZE, CANVAS_SIZE);
        continue;
      }
      const { points } = entry.stroke;
      if (points.length === 0) continue;
      ctx.strokeStyle = entry.stroke.color;
      ctx.lineWidth = entry.stroke.size;
      ctx.lineCap = 'round';
      ctx.lineJoin = 'round';
      ctx.beginPath();
      ctx.moveTo(points[0].x, points[0].y);
      for (let index = 1; index < points.length; index += 1) {
        ctx.lineTo(points[index].x, points[index].y);
      }
      // A single-point stroke is a dot, drawn as a zero-length line.
      if (points.length === 1) ctx.lineTo(points[0].x + 0.01, points[0].y + 0.01);
      ctx.stroke();
    }
  };

  // Starts a fresh round: the previous drawing is dropped instead of being
  // kept in the history, so undo cannot reach back into the last round.
  const resetCanvas = () => {
    historyRef.current = [];
    strokeRef.current = null;
    redraw();
    syncHistory();
  };

  const clearCanvas = () => {
    if (historyRef.current.length === 0) return;
    historyRef.current.push({ kind: 'clear' });
    strokeRef.current = null;
    redraw();
    syncHistory();
  };

  const undo = () => {
    if (historyRef.current.length === 0) return;
    historyRef.current.pop();
    strokeRef.current = null;
    redraw();
    syncHistory();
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

  const applyScore = (verdict: string) => {
    setScore((previous) => {
      const next = { ...previous };
      if (verdict === 'correct') {
        next.correct += 1;
        next.streak += 1;
      } else if (verdict === 'wrong') {
        next.wrong += 1;
        next.streak = 0;
      } else {
        next.streak = 0;
      }
      next.best = Math.max(next.best, next.streak);
      return next;
    });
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
        applyScore(response.result);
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
      const word = await invokePlugin<string>('start_round', { category });
      if (!word.trim()) throw new Error('未获取到题目');
      if (round !== roundRef.current) return;
      submittedRef.current = false;
      timeLeftRef.current = ROUND_MS;
      deadlineRef.current = performance.now() + ROUND_MS;
      setAnswer(word.trim());
      setTimeLeftMs(ROUND_MS);
      setTimeLeft(Math.ceil(ROUND_MS / 1000));
      setSubmitted(false);
      setResult(null);
      setError('');
      setExpired(false);
      resetCanvas();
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
    resetCanvas();
    return () => {
      mountedRef.current = false;
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
      stopTimer();
      void invokePlugin<null>('reset_round').catch(() => undefined);
    };
  }, []);

  useEffect(() => {
    try {
      window.localStorage.setItem(SCORE_STORAGE_KEY, JSON.stringify(score));
    } catch (reason) {
      console.warn('Unable to persist the draw-and-guess score', reason);
    }
  }, [score]);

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
    const stroke: Stroke = { color, size: brushSize, points: [pos] };
    historyRef.current.push({ kind: 'stroke', stroke });
    strokeRef.current = stroke;
    drawingRef.current = true;
    lastPosRef.current = pos;
    ctx.beginPath();
    ctx.moveTo(pos.x, pos.y);
    ctx.lineTo(pos.x + 0.01, pos.y + 0.01);
    ctx.strokeStyle = color;
    ctx.lineWidth = brushSize;
    ctx.stroke();
    syncHistory();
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
      const stroke = strokeRef.current;
      if (!target || !ctx || !last || !stroke) return;
      pendingPosRef.current = null;
      lastPosRef.current = target;
      stroke.points.push(target);
      // Stroke only the new segment; the whole path is never re-rendered.
      ctx.beginPath();
      ctx.moveTo(last.x, last.y);
      ctx.lineTo(target.x, target.y);
      ctx.strokeStyle = stroke.color;
      ctx.lineWidth = stroke.size;
      ctx.stroke();
      syncHistory();
    });
  };

  const endDraw = (event: PointerEvent<HTMLCanvasElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    drawingRef.current = false;
    pendingPosRef.current = null;
    lastPosRef.current = null;
    strokeRef.current = null;
  };

  const roundActive = Boolean(answer) && !submitted;

  return (
    <main className="yr-app dg-app">
      <header className="yr-header">
        <div className="yr-title">
          <h1>你画我猜</h1>
          <span className="yr-subtitle">画出题目，让角色来猜</span>
        </div>
        <div className="yr-header-meta">
          <div className="yr-score">
            <span className="yr-score-item">猜中 <b>{score.correct}</b></span>
            <span className="yr-score-item">连对 <b>{score.streak}</b></span>
            <span className="yr-score-item">最佳 <b>{score.best}</b></span>
          </div>
          <span className={`yr-pill${roundActive && timeLeft <= 5 ? ' warn' : ''}`}>{timeLeft} 秒</span>
          <button className="yr-icon-btn" type="button" onClick={() => void closeWindow()} aria-label="关闭">
            <X size={17} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div className={`dg-progress${timeLeft <= 5 ? ' urgent' : ''}`}>
        <div className="dg-progress-bar" style={{ width: `${(timeLeftMs / ROUND_MS) * 100}%` }} />
      </div>

      <section className="dg-body">
        <div className="dg-canvas-area">
          <canvas
            ref={canvasRef}
            onPointerDown={startDraw}
            onPointerMove={draw}
            onPointerUp={endDraw}
            onPointerCancel={endDraw}
            aria-label="绘画画布"
          />
        </div>
        <aside className="dg-tools yr-panel yr-scroll">
          {!answer ? (
            <div className="dg-idle">
              <h2 className="dg-idle-title">准备好了吗</h2>
              <p className="dg-idle-hint">选一个题目类别，在画布上画出题目，角色会来猜你的画。</p>
              <CategoryPicker category={category} onSelect={setCategory} />
              <button className="yr-btn primary block" type="button" onClick={() => void startGame()} disabled={starting}>
                {starting ? (
                  <>
                    出题中
                    <span className="yr-dots" aria-hidden="true"><i /><i /><i /></span>
                  </>
                ) : '开始游戏'}
              </button>
            </div>
          ) : result || expired ? (
            <div className="dg-round-end">
              {result ? (
                <div className={`dg-result${result.result === 'correct' ? ' correct' : ''}`}>
                  <div className="dg-result-title">
                    {result.result === 'correct'
                      ? '猜对了！'
                      : result.result === 'wrong'
                        ? `猜成了「${result.guess}」`
                        : '暂时没看懂'}
                  </div>
                  <div className="dg-result-rows">
                    <span className="dg-result-label">答案</span>
                    <span className="dg-result-value">{result.answer}</span>
                    <span className="dg-result-label">抽象程度</span>
                    <span className="dg-result-value">{result.abstract_level}</span>
                  </div>
                  {result.comment && <div className="dg-result-comment">{result.comment}</div>}
                </div>
              ) : (
                <div className="dg-timeout">
                  <strong>本轮超时</strong>
                  <span>还没有落笔，换一道题再试试。</span>
                </div>
              )}
              <CategoryPicker category={category} onSelect={setCategory} />
              <button className="yr-btn primary block" type="button" onClick={() => void startGame()} disabled={starting}>
                {starting ? (
                  <>
                    出题中
                    <span className="yr-dots" aria-hidden="true"><i /><i /><i /></span>
                  </>
                ) : '再来一题'}
              </button>
            </div>
          ) : (
            <div className="dg-playing">
              <div className="dg-prompt">
                <span>题目</span>
                <strong>{answer}</strong>
              </div>
              <div className="dg-field">
                <span className="dg-label">画笔颜色</span>
                <div className="dg-colors">
                  {COLORS.map((swatch, index) => (
                    <button
                      key={swatch}
                      className={`dg-color${color === swatch ? ' selected' : ''}`}
                      type="button"
                      aria-label={`选择颜色 ${COLOR_NAMES[index]}`}
                      aria-pressed={color === swatch}
                      onClick={() => setColor(swatch)}
                      style={{ backgroundColor: swatch }}
                    />
                  ))}
                </div>
              </div>
              <div className="dg-field">
                <span className="dg-label">画笔粗细</span>
                <div className="dg-size">
                  <span className="dg-size-preview" aria-hidden="true">
                    <i style={{ width: brushSize, height: brushSize, backgroundColor: color }} />
                  </span>
                  <input
                    type="range"
                    min={1}
                    max={16}
                    value={brushSize}
                    onChange={(event) => setBrushSize(Number(event.target.value))}
                    aria-label="画笔粗细"
                  />
                  <span className="dg-size-value">{brushSize}px</span>
                </div>
              </div>
              <div className="dg-actions">
                <button
                  className="yr-btn small"
                  type="button"
                  aria-label="撤销一笔"
                  onClick={undo}
                  disabled={submitted || historyVersion === 0}
                >
                  <Undo2 size={15} aria-hidden="true" />
                </button>
                <button
                  className="yr-btn small"
                  type="button"
                  aria-label="清空画布"
                  onClick={clearCanvas}
                  disabled={submitted || historyVersion === 0}
                >
                  <Eraser size={15} aria-hidden="true" />
                </button>
                <button
                  className="yr-btn small"
                  type="button"
                  aria-label="换一题"
                  onClick={() => void startGame()}
                  disabled={starting || submitting}
                >
                  <RefreshCw size={15} aria-hidden="true" />
                </button>
              </div>
              <button
                className="yr-btn primary block"
                type="button"
                onClick={() => void submitDrawing()}
                disabled={submitted || !hasDrawing}
              >
                <Send size={15} aria-hidden="true" />
                {submitting ? (
                  <>
                    识别中
                    <span className="yr-dots" aria-hidden="true"><i /><i /><i /></span>
                  </>
                ) : hasDrawing ? '提交绘画' : '请先画几笔'}
              </button>
            </div>
          )}
          {error && <div className="yr-error" role="alert">{error}</div>}
        </aside>
      </section>
    </main>
  );
}

document.body.className = 'draw-guess';
const root = document.getElementById('root');
if (!root) throw new Error('Missing plugin root element');
ReactDOM.createRoot(root).render(<StrictMode><DrawGuess /></StrictMode>);
