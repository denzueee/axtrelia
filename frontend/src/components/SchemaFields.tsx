/** The inputs of a connector's settings, drawn from the manifest alone. */
import type { Field, Pair, Value, Values } from "../lib/schema.ts";

interface Props {
  fields: Field[];
  values: Values;
  errors: Record<string, string>;
  /** Credential names that are already stored. */
  stored?: string[];
  onChange: (key: string, value: Value) => void;
}

export function SchemaFields({ fields, values, errors, stored = [], onChange }: Props) {
  return fields.map((field) => (
    <SchemaField
      key={field.key}
      field={field}
      value={values[field.key]}
      error={errors[field.key]}
      stored={field.part === "auth" && stored.includes(field.name)}
      onChange={(value) => onChange(field.key, value)}
    />
  ));
}

function SchemaField({
  field,
  value,
  error,
  stored,
  onChange,
}: {
  field: Field;
  value: Value | undefined;
  error: string | undefined;
  stored: boolean;
  onChange: (value: Value) => void;
}) {
  const id = `field-${field.part}-${field.name}`;
  const help = stored ? "Stored. Enter a new value to replace it." : field.help;
  const described = [help && `${id}-help`, error && `${id}-error`].filter(Boolean).join(" ");
  const common = {
    id,
    "aria-invalid": error ? true : undefined,
    "aria-describedby": described || undefined,
  };
  const notes = (
    <>
      {help && (
        <p className="help" id={`${id}-help`}>
          {help}
        </p>
      )}
      {error && (
        <p className="error" id={`${id}-error`}>
          {error}
        </p>
      )}
    </>
  );

  if (field.kind === "boolean") {
    return (
      <div className="field">
        <label className="check">
          <input
            {...common}
            type="checkbox"
            checked={value === true}
            onChange={(event) => onChange(event.target.checked)}
          />
          {field.label}
        </label>
        {notes}
      </div>
    );
  }

  if (field.kind === "pairs") {
    const pairs = (value ?? []) as Pair[];
    const set = (index: number, part: 0 | 1, text: string) =>
      onChange(
        pairs.map((pair, i) => {
          if (i !== index) return pair;
          return part === 0 ? [text, pair[1]] : [pair[0], text];
        }),
      );
    return (
      <fieldset className="field" aria-describedby={described || undefined}>
        <legend>{field.label}</legend>
        {pairs.map(([name, text], index) => (
          <div className="pair" key={index}>
            <input
              aria-label={`${field.label} name ${index + 1}`}
              value={name}
              onChange={(event) => set(index, 0, event.target.value)}
            />
            <input
              aria-label={`${field.label} value ${index + 1}`}
              value={text}
              onChange={(event) => set(index, 1, event.target.value)}
            />
            <button
              type="button"
              className="button button-ghost"
              aria-label={`Remove ${field.label} line ${index + 1}`}
              onClick={() => onChange(pairs.filter((_, i) => i !== index))}
            >
              Remove
            </button>
          </div>
        ))}
        <button type="button" className="button" onClick={() => onChange([...pairs, ["", ""]])}>
          Add line
        </button>
        {notes}
      </fieldset>
    );
  }

  const text = String(value ?? "");
  return (
    <div className="field">
      <label htmlFor={id}>
        {field.label}
        {field.required && <span className="required"> (required)</span>}
      </label>
      {field.kind === "choice" ? (
        <select {...common} value={text} onChange={(event) => onChange(event.target.value)}>
          {field.fallback === undefined && <option value="">Choose one</option>}
          {field.options.map((option) => (
            <option key={String(option)} value={String(option)}>
              {String(option)}
            </option>
          ))}
        </select>
      ) : field.kind === "json" ? (
        <textarea
          {...common}
          rows={4}
          value={text}
          onChange={(event) => onChange(event.target.value)}
        />
      ) : (
        <input
          {...common}
          type={field.kind === "secret" ? "password" : "text"}
          autoComplete={field.kind === "secret" ? "new-password" : "off"}
          inputMode={field.kind === "integer" || field.kind === "number" ? "decimal" : undefined}
          maxLength={field.maxLength}
          spellCheck={false}
          value={text}
          onChange={(event) => onChange(event.target.value)}
        />
      )}
      {notes}
    </div>
  );
}
