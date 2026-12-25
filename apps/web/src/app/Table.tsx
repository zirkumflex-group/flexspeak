/** The same as a chart, to read. */
export function Table({ head, rows }: { head: string[]; rows: string[][] }) {
  return (
    <details className="table">
      <summary>As a table</summary>
      <div tabIndex={0} role="region" aria-label={head.join(', ')}>
        <table>
          <thead>
            <tr>
              {head.map((text, i) => (
                <th key={i} scope="col">
                  {text}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map(([first, ...cells], i) => (
              <tr key={i}>
                <th scope="row">{first}</th>
                {cells.map((cell, j) => (
                  <td key={j}>{cell}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </details>
  );
}
