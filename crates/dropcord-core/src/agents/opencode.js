// Přidá do OpenCode jednoho poskytovatele z Dropcordu. Každý další má vlastní soubor. Co je na
// druhé straně právě načtené, čte průběžně, takže se po výměně modelu nemusí nic nastavovat.

const baseURL = "BASE_URL"
const id = "PROVIDER_ID"
const owner = "PROVIDER_NAME"
// Co měl poskytovatel naposledy. Platí, dokud se seznam nenačte, například když je vypnutý.
const last = "LAST_MODEL"
const interval = 10_000
// Jediný neúspěšný dotaz může být jen krátký výpadek sítě.
const patience = 2

const known = {
  id: "auto",
  name: owner === "Automatic switching" ? owner : `${last.name ?? "Shared model"} (${owner})`,
  context_length: last.context,
}

const positive = (...values) => values.find((value) => Number.isInteger(value) && value > 0)

// Názvy určuje poskytovatel a OpenCode je vypisuje do terminálu.
const text = (value) =>
  typeof value === "string" ? value.replace(/[\p{Cc}\p{Bidi_C}]/gu, "").slice(0, 200) : undefined

const read = (model) => {
  // Bez údaje raději méně. Delší prompt by engine odmítl.
  const context = positive(model.context_length, model.meta?.n_ctx, model.max_model_len) ?? 32_768
  const images = model.architecture?.input_modalities?.includes("image")
  return {
    id: model.id,
    // Obsahuje i zdroj. Označení `auto` zůstává jen v `id`, aby výběr platil i po výměně modelu.
    name: text(model.name) ?? model.id,
    capabilities: { tools: true, input: images ? ["text", "image"] : ["text"], output: ["text"] },
    limit: { context, output: Math.min(32_000, Math.floor(context / 4)) },
  }
}

export default {
  id,
  async setup(ctx) {
    let models = [read(known)]
    let missed = patience

    // Jiné místo, kde by OpenCode ukázalo, že model teď nejde použít, není.
    const shown = () =>
      missed < patience
        ? models
        : models.map((model) => ({ ...model, name: `OFFLINE ${model.name}` }))

    // Při výpadku nebo výměně modelu platí poslední známý stav.
    const load = async () => {
      const response = await fetch(`${baseURL}/models`, { signal: AbortSignal.timeout(2_000) })
      const data = (await response.json()).data ?? []
      const list = data.filter((model) => model.id && model.id === text(model.id)).slice(0, 100)
      if (!response.ok || list.length === 0) throw new Error("no model")
      models = list.map(read)
    }

    const changed = async () => {
      const before = JSON.stringify(shown())
      await load().then(() => (missed = 0), () => missed++)
      return JSON.stringify(shown()) !== before
    }

    await changed()
    await ctx.provider.transform((editor) => {
      editor.add({
        info: {
          id,
          name: "Dropcord",
          activation: "enabled",
          package: "@opencode/ai/providers/openai-compatible",
          settings: { baseURL },
        },
        models: [],
      })
      for (const model of shown()) {
        editor.models.update(id, model.id, (draft) => Object.assign(draft, model))
      }
    })

    const timer = setInterval(async () => {
      if (await changed()) await ctx.provider.reload()
    }, interval)
    return () => clearInterval(timer)
  },
}
