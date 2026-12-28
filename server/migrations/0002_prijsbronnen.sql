-- Per keten bijhouden wanneer de prijzen in Checkjebon echt veranderden: het bestand ververst dagelijks, sommige ketens niet.
create table catalog_chains (
  chain text primary key,
  hash text not null,
  changed_at timestamptz
);
-- Aanbiedingen van PrijsProfeet, per keten opgehaald en voor alle huishoudens gedeeld.
create table promo_items (
  chain text not null,
  ext_id text not null,
  data jsonb not null,
  primary key (chain, ext_id)
);
create table promo_chains (
  chain text primary key,
  fetched_at timestamptz,
  tried_at timestamptz,
  due boolean not null default false,
  items int not null default 0,
  error text
);
-- Per huishouden de stand die het laatst is overgenomen.
create table promo_applied (
  household_id uuid primary key references households(id) on delete cascade,
  stamp text not null
);
create index on docs (household_id) where kind = 'actie';
-- Wie openbare webprijzen aan had staan, krijgt ook de aanbiedingen. Uit te zetten bij Instellingen.
update households set settings = jsonb_set(settings, '{integrations,prijsprofeet}', settings->'integrations'->'checkjebon')
  where settings->'integrations' ? 'checkjebon';
