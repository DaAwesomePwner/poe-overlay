import { createRoot } from "react-dom/client";

function Overlay() {
  return <div aria-hidden="true" />;
}

createRoot(document.getElementById("root")!).render(<Overlay />);
