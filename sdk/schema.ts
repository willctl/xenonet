// A schema that is a JSON Schema for the harness and a static type for the script, from one
// expression, so the two can't drift apart.

export type Schema<T> = { readonly json: Record<string, unknown>; readonly optional?: boolean; readonly _type?: T };
export type Infer<S> = S extends Schema<infer T> ? T : never;

type Shape = Record<string, Schema<unknown>>;
type OptionalKeys<S extends Shape> = { [K in keyof S]: S[K] extends { optional: true } ? K : never }[keyof S];
type ObjectOf<S extends Shape> = { [K in Exclude<keyof S, OptionalKeys<S>>]: Infer<S[K]> } & { [K in OptionalKeys<S>]?: Infer<S[K]> };

const of = <T>(json: Record<string, unknown>, about?: string): Schema<T> => ({ json: about ? { ...json, description: about } : json });

/** Every builder takes a last `about`, which the model reads. */
export const t = {
  string: (about?: string) => of<string>({ type: "string" }, about),
  number: (about?: string) => of<number>({ type: "number" }, about),
  boolean: (about?: string) => of<boolean>({ type: "boolean" }, about),
  enum: <const V extends readonly string[]>(values: V, about?: string) => of<V[number]>({ type: "string", enum: values }, about),
  array: <T>(item: Schema<T>, about?: string) => of<T[]>({ type: "array", items: item.json }, about),
  optional: <T>(inner: Schema<T>): Schema<T> & { optional: true } => ({ json: inner.json, optional: true }),
  object: <S extends Shape>(shape: S, about?: string) =>
    of<ObjectOf<S>>({
      type: "object",
      properties: Object.fromEntries(Object.entries(shape).map(([k, s]) => [k, s.json])),
      required: Object.keys(shape).filter((k) => !shape[k].optional),
      additionalProperties: false,
    }, about),
};

/** What is wrong with a value, one line per fault; empty when it fits. */
export function faults(json: any, value: unknown, at = "$"): string[] {
  const is = value === null ? "null" : Array.isArray(value) ? "array" : typeof value;
  if (is !== json.type) return [`${at}: expected ${json.type}, got ${is}`];
  if (json.enum && !json.enum.includes(value)) return [`${at}: expected one of ${json.enum.join(", ")}`];
  if (json.type === "array") return (value as unknown[]).flatMap((v, i) => faults(json.items, v, `${at}[${i}]`));
  if (json.type !== "object") return [];
  const v = value as Record<string, unknown>;
  return [
    ...json.required.filter((k: string) => !Object.hasOwn(v, k)).map((k: string) => `${at}.${k}: missing`),
    ...Object.keys(v).flatMap((k) => (Object.hasOwn(json.properties, k) ? faults(json.properties[k], v[k], `${at}.${k}`) : [`${at}.${k}: not in the schema`])),
  ];
}
