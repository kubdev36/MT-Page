-- Thông tin khách hàng: the phone, email and address of a customer, and the name a staff member gives them.
-- A phone or email the customer writes is taken (database::contacts) unless a staff member typed one: `*_by_staff`.
-- `*_at`: when the customer wrote the one taken, so that a message that arrives late does not replace a newer one.
ALTER TABLE customers
    ADD COLUMN phone          TEXT,
    ADD COLUMN phone_by_staff BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN phone_at       TIMESTAMPTZ,
    ADD COLUMN email          TEXT,
    ADD COLUMN email_by_staff BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN email_at       TIMESTAMPTZ,
    ADD COLUMN address        TEXT;

-- Every phone a customer wrote, once: the "other numbers" of the customer panel, and the phones collected per day
-- of the reports to come.
CREATE TABLE customer_phones (
    customer_id      BIGINT      NOT NULL REFERENCES customers (id),
    phone            TEXT        NOT NULL,
    first_message_id BIGINT      NOT NULL REFERENCES messages (id),
    first_seen_at    TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (customer_id, phone)
);
CREATE INDEX idx_customer_phones_seen ON customer_phones (first_seen_at);

-- Phân quyền: "Sửa thông tin khách hàng", given to every group there is (a new group gets the rights it is given).
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, 'customer.edit' FROM permission_groups g
ON CONFLICT DO NOTHING;
