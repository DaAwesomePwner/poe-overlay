import { createRoot } from "react-dom/client";

function Inspector() {
  return (
    <main style={{ padding: 32 }}>
      <h1 style={{ color: "#ecc485", fontFamily: "Georgia, serif" }}>
        Ange Shop Inspector
      </h1>
      <p>No shop snapshot loaded.</p>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<Inspector />);
