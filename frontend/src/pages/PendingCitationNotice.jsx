import { Link } from 'react-router-dom';

export function PendingCitationNotice({ count }) {
  if (!(count > 0)) return null;
  return <p role="status" className="qualification">
    {count === 1 ? 'One proposed citation needs verification.' : `${count} proposed citations need verification.`}
    {' '}<Link to="/reasoning">Review the affected claims</Link>
  </p>;
}
