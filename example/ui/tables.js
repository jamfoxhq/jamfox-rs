// The example's page: the lobby's list of open tables, a button that opens one, and the table the
// player last opened, with a button that closes it.

const $ = (id) => document.getElementById(id);

const world = jamfox.join({
  joined: ({ player }) => ($("me").textContent = `You are ${player}.`),
  ended: ({ message }) => ($("me").textContent = message),
});

const lobby = world.open("lobby", "main", {
  on: {
    Tables: ({ tables }) => {
      const items = tables.map((number) => {
        const item = document.createElement("li");
        item.textContent = `Table ${number}`;
        return item;
      });
      $("tables").replaceChildren(...items);
    },
  },
});

let table = null;

$("open").addEventListener("click", async () => {
  const number = Number($("number").value);
  await lobby.send("Open", { table: number });
  table?.close();
  $("at").textContent = `Table ${number}`;
  table = world.open("table", String(number), {
    on: {
      Welcome: ({ opened_by }) => {
        $("welcome").textContent = opened_by
          ? `Opened by ${opened_by}.`
          : "Nobody opened this table.";
        $("close").hidden = false;
      },
    },
    ended: () => {
      $("at").textContent = "";
      $("welcome").textContent = "The table has closed.";
      $("close").hidden = true;
    },
  });
});

$("close").addEventListener("click", () => table?.send("Close", null));
