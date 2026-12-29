/** One answer from `/api/ask`: text, synthesizer, confidence, gaps and citations. */
import { citationTarget, confidenceLabel } from '../answer';
import type { Answer } from '../types';
import './answer-view.css';
import { Badge, Button } from '../ui';

export interface AnswerViewProps {
  answer: Answer;
  /** `status.synthesizer`: what an ask would use now. */
  configured: string | null;
  canWrite: boolean | null;
  onOpenAtom: (id: string, title: string) => void;
  onConnectOpenRouter?: () => void;
}

export function AnswerView({ answer, configured, canWrite, onOpenAtom, onConnectOpenRouter }: AnswerViewProps) {
  return (
    <div className="kt-answer">
      <p className="kt-answer-text">{answer.answer}</p>
      <p className="kt-answer-meta">
        <Badge tone="accent">{answer.synthesizer || 'unknown synthesizer'}</Badge>
        <span>confidence {confidenceLabel(answer.confidence)}</span>
      </p>
      {configured === 'extractive' && (
        <p className="kt-answer-nollm" role="note">
          No LLM is configured, so this text is extracted from matching memories.{' '}
          {canWrite && onConnectOpenRouter
            ? <Button onClick={onConnectOpenRouter}>Connect OpenRouter</Button>
            : 'An admin can connect OpenRouter from the menu.'}
        </p>
      )}
      {!!answer.gaps?.length && (
        <>
          <h4>Gaps</h4>
          <ul>{answer.gaps.map((gap) => <li key={gap}>{gap}</li>)}</ul>
        </>
      )}
      <h4>Citations</h4>
      {answer.citations.length === 0 ? (
        <p className="kt-answer-meta">No citations came with this answer.</p>
      ) : (
        <ol>
          {answer.citations.map((citation, i) => {
            const target = citationTarget(citation);
            const label = citation.title || citation.source_id;
            return (
              <li key={`${citation.atom_id ?? citation.url ?? citation.source_id}:${i}`}>
                {target.kind === 'atom' && (
                  <button type="button" onClick={() => onOpenAtom(target.id, label)}>{label}</button>
                )}
                {target.kind === 'url' && <a href={target.href} target="_blank" rel="noreferrer">{label}</a>}
                {target.kind === 'none' && <span>{label}</span>}
                <span className="kt-answer-source"> {citation.source}</span>
              </li>
            );
          })}
        </ol>
      )}
    </div>
  );
}
