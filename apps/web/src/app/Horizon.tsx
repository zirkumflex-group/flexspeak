import { faces, placed, range } from '../lib/peaks';
import './horizon.css';

const HEIGHTS = [
  0.38, 0.52, 0.44, 0.6, 0.35, 0.28, 0.42, 0.3, 0.46, 0.66, 0.5, 0.72, 0.9, 0.64, 0.78, 0.58, 0.42, 0.5, 0.36,
  0.55, 0.47, 0.68, 1, 0.74, 0.82, 0.6, 0.7, 0.48,
];

/** A mountain range that means nothing, along the bottom of the page. */
export const Horizon = () => (
  <div className="horizon" aria-hidden="true">
    <svg viewBox={`0 0 ${HEIGHTS.length} 1`} preserveAspectRatio="none">
      {range(HEIGHTS, 1).map((peak) => {
        const { light, dark } = faces(peak.index);
        return (
          <g key={peak.index} transform={placed({ ...peak, half: peak.half * 1.5 })}>
            <path className="edge" d={light} />
            <path className="edge" d={dark} />
            <path className="front" d={light} />
            <path className="back" d={dark} />
          </g>
        );
      })}
    </svg>
  </div>
);
